//! One WebView2 view, made as the browser makes its website views, but with scripts off
//! and without a network: whoever opens it answers every request.

use crate::client::Kind;
use crate::folder::Got;
use crate::recording::View;
use crate::trace;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER,
    ICoreWebView2, ICoreWebView2_13, ICoreWebView2Controller3, ICoreWebView2Environment,
    ICoreWebView2WebResourceRequestedEventArgs,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    ExecuteScriptCompletedHandler, NavigationCompletedEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{BOOL, HSTRING, Interface, PWSTR, w};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::platform::windows::EventLoopBuilderExtWindows;
use winit::window::{Window, WindowId, WindowLevel};
use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

/// How long a page may take to load from files that are all at hand.
pub const LOADING: Duration = Duration::from_secs(60);
/// How long WebView2 may take for anything else.
const ANSWER: Duration = Duration::from_secs(60);
/// Every name leads nowhere, so nothing can reach the network past our answers.
const NO_NETWORK: &str = "--host-resolver-rules=\"MAP * ~NOTFOUND\"";

pub type Result<T> = std::result::Result<T, String>;

pub fn text(error: impl std::fmt::Display) -> String {
    format!("the system engine: {error}")
}

/// Says what is at an address, or that nothing was saved for it.
pub type Answers = Box<dyn FnMut(&str, Kind) -> Option<Got>>;

/// Who uses the window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// The program, on a page of files. It takes no keyboard focus.
    Program,
    /// A person, on the real site. The page's scripts are off here too.
    Person,
}

struct Frame {
    for_whom: Use,
    window: Option<Window>,
    closed: bool,
}

impl ApplicationHandler for Frame {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Beside whoever works at this computer, if there is another screen.
        let main = events.primary_monitor();
        let other = events
            .available_monitors()
            .find(|screen| Some(screen) != main.as_ref());
        let person = self.for_whom == Use::Person;
        let screen = if person { main } else { other.or(main) };
        let at = screen.map_or(PhysicalPosition::new(0, 0), |screen| screen.position());
        let look = Window::default_attributes()
            .with_title("Saved pages")
            .with_position(at)
            .with_inner_size(PhysicalSize::new(View::WIDE.width, View::WIDE.height))
            .with_decorations(person)
            .with_maximized(person)
            .with_active(person);
        // WebView2 may do less for a window that others hide.
        let level = if person {
            WindowLevel::Normal
        } else {
            WindowLevel::AlwaysOnTop
        };
        self.window = events.create_window(look.with_window_level(level)).ok();
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            self.closed = true;
        }
    }
}

#[derive(Default)]
struct Shared {
    answers: RefCell<Option<Answers>>,
    /// Whether the page that was opened last has loaded, and if it did well.
    loaded: Cell<Option<bool>>,
    trace: RefCell<Vec<trace::Event>>,
    trace_ended: Cell<bool>,
    /// What was dragged last.
    dragged: RefCell<Option<Value>>,
}

/// A new folder for WebView2's own files, cookies included, which is gone afterwards. Two
/// processes with the same one would share their engine.
struct Profile(PathBuf);

impl Profile {
    fn new() -> Profile {
        let all = std::env::temp_dir().join("rust-browser-saved-pages");
        Profile(all.join(std::process::id().to_string()))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // WebView2's processes end a little later than its view.
        for _ in 0..100 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("{} could not be removed", self.0.display());
    }
}

/// Only one can be made in a process.
pub struct Browser {
    // In the order in which they have to go.
    view: WebView,
    shared: Rc<Shared>,
    _context: WebContext,
    frame: Frame,
    events: EventLoop<()>,
    _profile: Profile,
}

impl Browser {
    pub fn open(for_whom: Use) -> Result<Browser> {
        let profile = Profile::new();
        let mut events = EventLoop::builder();
        // Tests run in threads of their own.
        let mut events = events.with_any_thread(true).build().map_err(text)?;
        let mut frame = Frame {
            for_whom,
            window: None,
            closed: false,
        };
        let start = Instant::now();
        while frame.window.is_none() && start.elapsed() < ANSWER {
            events.pump_app_events(Some(Duration::from_millis(5)), &mut frame);
        }
        let window = frame.window.as_ref().ok_or("no window could be opened")?;
        let mut context = WebContext::new(Some(profile.0.clone()));
        let arguments = if for_whom == Use::Program {
            NO_NETWORK
        } else {
            ""
        };
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_additional_browser_args(arguments)
            .with_autoplay(false)
            .with_hotkeys_zoom(true)
            .with_clipboard(false)
            .with_browser_extensions_enabled(true)
            .with_focused(for_whom == Use::Person)
            .with_bounds(bounds(window.inner_size()))
            .build_as_child(window)
            .map_err(text)?;
        let browser = Browser {
            view,
            shared: Rc::default(),
            _context: context,
            frame,
            events,
            _profile: profile,
        };
        browser.set_up().map_err(text)?;
        if for_whom == Use::Program {
            browser.answer().map_err(text)?;
            browser.hear_traces()?;
            browser.hear_drags()?;
        }
        Ok(browser)
    }

    pub fn core(&self) -> ICoreWebView2 {
        self.view.webview()
    }

    fn set_up(&self) -> windows::core::Result<()> {
        let core = self.core();
        let shared = self.shared.clone();
        // SAFETY: calls on the live view, on the thread that made it. The handler owns
        // what it uses.
        unsafe {
            core.Settings()?.SetIsScriptEnabled(false)?;
            let profile = core.cast::<ICoreWebView2_13>()?.Profile()?;
            profile.SetPreferredColorScheme(COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT)?;
            let controller = self.view.controller().cast::<ICoreWebView2Controller3>()?;
            controller.SetShouldDetectMonitorScaleChanges(false)?;
            controller.SetRasterizationScale(1.0)?;
            core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, what| {
                    let mut well = BOOL::default();
                    if let Some(what) = what {
                        what.IsSuccess(&mut well)?;
                    }
                    shared.loaded.set(Some(well.as_bool()));
                    Ok(())
                })),
                &mut 0,
            )
        }
    }

    /// Has `answers` decide what every request gets.
    fn answer(&self) -> windows::core::Result<()> {
        let (core, environment) = (self.core(), self.view.environment());
        let shared = self.shared.clone();
        // SAFETY: as in `set_up`. The strings and streams given to WebView2 live until
        // these calls return, and it copies what it keeps.
        unsafe {
            core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, asked| {
                    let Some(asked) = asked else { return Ok(()) };
                    let mut address = PWSTR::null();
                    asked.Request()?.Uri(&mut address)?;
                    let address = take_pwstr(address);
                    if !address.starts_with("http") {
                        return Ok(());
                    }
                    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    asked.ResourceContext(&mut context)?;
                    let kind = match context {
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => Some(Kind::Page),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Some(Kind::Picture),
                        // The icon for a tab, which nothing on the page shows.
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER if wants_picture(&asked)? => None,
                        _ => Some(Kind::Other),
                    };
                    let mut answers = shared.answers.borrow_mut();
                    let answers = kind.zip(answers.as_mut());
                    let got = answers.and_then(|(kind, answers)| answers(&address, kind));
                    asked.SetResponse(&response(&environment, got)?)
                })),
                &mut 0,
            )
        }
    }

    pub fn answer_with(&self, answers: Answers) {
        *self.shared.answers.borrow_mut() = Some(answers);
    }

    /// Lets everything go on until something is true, or a time has passed.
    pub fn run(&mut self, longest: Duration, done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            let left = longest.saturating_sub(start.elapsed());
            if left.is_zero() || self.frame.closed {
                return false;
            }
            let look = left.min(Duration::from_millis(5));
            self.events.pump_app_events(Some(look), &mut self.frame);
        }
        true
    }

    /// Lets everything go on for this time.
    pub fn wait(&mut self, time: Duration) {
        self.run(time, || false);
    }

    pub fn is_closed(&self) -> bool {
        self.frame.closed
    }

    pub fn set_title(&self, title: &str) {
        if let Some(window) = &self.frame.window {
            window.set_title(title);
        }
    }

    pub fn set_view(&self, view: View) -> Result<()> {
        self.set_size(view.width, view.height)?;
        self.set_zoom(f64::from(view.zoom) / 100.0)
    }

    pub fn set_size(&self, width: u32, height: u32) -> Result<()> {
        let size = PhysicalSize::new(width, height);
        self.view.set_bounds(bounds(size)).map_err(text)
    }

    pub fn set_zoom(&self, zoom: f64) -> Result<()> {
        // SAFETY: a call on the live view, on the thread that made it.
        unsafe { self.view.controller().SetZoomFactor(zoom) }.map_err(text)
    }

    /// Starts to open an address. `loaded` says when it is there.
    pub fn go(&self, address: &str) -> Result<()> {
        self.shared.loaded.set(None);
        // SAFETY: as in `set_zoom`. The text lives until the call returns.
        unsafe { self.core().Navigate(&HSTRING::from(address)) }.map_err(text)
    }

    /// Opens a page, and waits until it and all its files are there.
    pub fn load(&mut self, address: &str, longest: Duration) -> Result<()> {
        self.go(address)?;
        self.loaded(address, longest)
    }

    pub fn loaded(&mut self, address: &str, longest: Duration) -> Result<()> {
        let shared = self.shared.clone();
        self.run(longest, || shared.loaded.get().is_some());
        match shared.loaded.get() {
            Some(true) => Ok(()),
            Some(false) => Err(format!("{address} did not load")),
            None => Err(format!("{address} had not loaded after {longest:?}")),
        }
    }

    /// Has it ask for every file again each time.
    pub fn without_cache(&mut self) -> Result<()> {
        self.call("Network.enable", &json!({}))?;
        self.call("Network.setCacheDisabled", &json!({"cacheDisabled": true}))
    }

    /// Whether a page has loaded since this was last asked.
    pub fn take_loaded(&self) -> Option<bool> {
        self.shared.loaded.take()
    }

    /// Runs a script of ours in the page, which works although its own are off, and gives
    /// what it says as JSON.
    pub fn ask(&mut self, script: &str) -> Result<String> {
        let answer = Rc::new(RefCell::new(None));
        let answered = answer.clone();
        // SAFETY: as in `go`. The handler owns what it uses.
        unsafe {
            self.core().ExecuteScript(
                &HSTRING::from(script),
                &ExecuteScriptCompletedHandler::create(Box::new(move |result, json| {
                    *answered.borrow_mut() = Some(result.map(|()| json));
                    Ok(())
                })),
            )
        }
        .map_err(text)?;
        self.run(ANSWER, || answer.borrow().is_some());
        let answer = answer
            .take()
            .ok_or("the system engine did not answer a script")?;
        answer.map_err(text)
    }

    /// Calls a method of the DevTools protocol.
    pub fn call(&mut self, method: &str, parameters: &Value) -> Result<()> {
        let answer = Rc::new(RefCell::new(None));
        let answered = answer.clone();
        // SAFETY: as in `ask`.
        unsafe {
            self.core().CallDevToolsProtocolMethod(
                &HSTRING::from(method),
                &HSTRING::from(parameters.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
                    *answered.borrow_mut() = Some(result);
                    Ok(())
                })),
            )
        }
        .map_err(text)?;
        self.run(ANSWER, || answer.borrow().is_some());
        let answer = answer
            .take()
            .ok_or_else(|| format!("{method} was not answered"))?;
        answer.map_err(|e| format!("{method}: {e}"))
    }

    pub fn start_trace(&mut self) -> Result<()> {
        self.shared.trace_ended.set(false);
        let categories = json!({"includedCategories": trace::CATEGORIES});
        let how = json!({"traceConfig": categories, "transferMode": "ReportEvents"});
        self.call("Tracing.start", &how)
    }

    pub fn end_trace(&mut self) -> Result<Vec<trace::Event>> {
        self.call("Tracing.end", &json!({}))?;
        let shared = self.shared.clone();
        if !self.run(ANSWER, || shared.trace_ended.get()) {
            return Err("the system engine did not end its trace".to_owned());
        }
        Ok(shared.trace.take())
    }

    /// Has the page be told of a mouse at this point of its area, with its main button held
    /// or not.
    fn mouse(&mut self, what: &str, [x, y]: [f64; 2], clicks: u8, held: bool) -> Result<()> {
        let how = json!({"type": what, "x": x, "y": y, "button": "left",
            "buttons": u8::from(held), "clickCount": clicks});
        self.call("Input.dispatchMouseEvent", &how)
    }

    /// Clicks so many times in a row at a point of the page area.
    pub fn click(&mut self, at: [f64; 2], clicks: u8) -> Result<()> {
        for click in 1..=clicks {
            self.mouse("mousePressed", at, click, true)?;
            self.mouse("mouseReleased", at, click, false)?;
        }
        Ok(())
    }

    /// The text that is marked, as Ctrl+C would copy it. Whoever records may be using this
    /// computer, so it does not go over the clipboard: `at` is on marked text, which is
    /// dragged from there a little, and what is dragged has the same text.
    pub fn marked_text(&mut self, at: [f64; 2]) -> Result<String> {
        self.call("Input.setInterceptDrags", &json!({"enabled": true}))?;
        // A page that has only just been drawn can miss the first press.
        let mut dragged = None;
        for _ in 0..3 {
            dragged = self.drag(at)?;
            if dragged.is_some() {
                break;
            }
        }
        self.call("Input.setInterceptDrags", &json!({"enabled": false}))?;
        let data = dragged.ok_or("nothing marked could be dragged")?;
        let items = data["items"].as_array().into_iter().flatten();
        let mut texts = items.filter(|item| item["mimeType"] == "text/plain");
        let text = texts.next().and_then(|item| item["data"].as_str());
        let text = text.ok_or("what was dragged has no text")?;
        Ok(text.replace("\r\n", "\n"))
    }

    /// Drags what is marked at this point a little, and gives what Edge would drag.
    fn drag(&mut self, at: [f64; 2]) -> Result<Option<Value>> {
        let shared = self.shared.clone();
        shared.dragged.take();
        self.mouse("mousePressed", at, 1, true)?;
        for step in 1..=5 {
            let to = [at[0] + 5.0 * f64::from(step), at[1]];
            self.mouse("mouseMoved", to, 0, true)?;
        }
        self.run(Duration::from_millis(500), || {
            shared.dragged.borrow().is_some()
        });
        let data = shared.dragged.take();
        if let Some(data) = &data {
            // Only a drag that was cancelled over the page lets another start.
            for what in ["dragEnter", "dragCancel"] {
                let how = json!({"type": what, "x": at[0], "y": at[1], "data": data});
                self.call("Input.dispatchDragEvent", &how)?;
            }
        }
        self.mouse("mouseReleased", at, 1, false)?;
        Ok(data)
    }

    /// Keeps what is dragged.
    fn hear_drags(&self) -> Result<()> {
        let shared = self.shared.clone();
        self.on("Input.dragIntercepted", move |parameters| {
            *shared.dragged.borrow_mut() = Some(parameters["data"].take());
        })
    }

    /// Keeps what traces say.
    fn hear_traces(&self) -> Result<()> {
        let shared = self.shared.clone();
        self.on("Tracing.dataCollected", move |parameters| {
            let Value::Array(events) = parameters["value"].take() else {
                return;
            };
            let events = events
                .into_iter()
                .filter_map(|event| serde_json::from_value(event).ok());
            let used = events.filter(trace::Event::is_used);
            shared.trace.borrow_mut().extend(used);
        })?;
        let shared = self.shared.clone();
        self.on("Tracing.tracingComplete", move |_| {
            shared.trace_ended.set(true)
        })
    }

    /// Calls `then` with what comes with every such event of the DevTools protocol.
    fn on(&self, event: &str, mut then: impl FnMut(&mut Value) + 'static) -> Result<()> {
        let heard = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, what| {
            if let Some(what) = what {
                let mut parameters = PWSTR::null();
                // SAFETY: WebView2 gives a string that is ours to free, which `take_pwstr`
                // does.
                let parameters = unsafe {
                    what.ParameterObjectAsJson(&mut parameters)?;
                    take_pwstr(parameters)
                };
                if let Ok(mut parameters) = serde_json::from_str(&parameters) {
                    then(&mut parameters);
                }
            }
            Ok(())
        }));
        // SAFETY: as in `ask`.
        unsafe {
            let receiver = self
                .core()
                .GetDevToolsProtocolEventReceiver(&HSTRING::from(event));
            receiver.and_then(|r| r.add_DevToolsProtocolEventReceived(&heard, &mut 0))
        }
        .map_err(text)
    }
}

fn bounds(size: PhysicalSize<u32>) -> Rect {
    Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: size.into(),
    }
}

fn wants_picture(
    asked: &ICoreWebView2WebResourceRequestedEventArgs,
) -> windows::core::Result<bool> {
    let mut accepts = PWSTR::null();
    // SAFETY: `asked` cannot leave the thread that made the view. The string is ours to free.
    unsafe {
        let headers = asked.Request()?.Headers()?;
        headers.GetHeader(w!("Accept"), &mut accepts)?;
        Ok(take_pwstr(accepts).starts_with("image/"))
    }
}

/// What WebView2 is given for a request. It takes contents only unpacked.
fn response(
    environment: &ICoreWebView2Environment,
    got: Option<Got>,
) -> windows::core::Result<
    webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2WebResourceResponse,
> {
    let bytes = got.as_ref().and_then(|got| got.unpacked().ok());
    let status = got.as_ref().map_or(404, |got| i32::from(got.status));
    let mut headers = String::new();
    for (name, value) in got.iter().flat_map(|got| &got.headers) {
        // They are not packed any more.
        if name != "content-encoding" && !value.contains(['\r', '\n']) {
            headers += &format!("{name}: {value}\r\n");
        }
    }
    // SAFETY: the contents are copied into the stream, and the strings live until the call
    // returns.
    unsafe {
        let contents = SHCreateMemStream(bytes.as_deref());
        environment.CreateWebResourceResponse(
            contents.as_ref(),
            status,
            &HSTRING::from("Saved"),
            &HSTRING::from(headers),
        )
    }
}

/// The computer's own clock in microseconds, which Chromium's trace uses too.
pub fn now() -> f64 {
    let (mut count, mut each_second) = (0, 0);
    // SAFETY: both write to a number of ours, and never fail on Windows XP and later.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut each_second);
    }
    count as f64 * 1e6 / each_second as f64
}
