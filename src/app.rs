use crate::{
    engine::{self, Engine},
    library_worker::{self, Worker},
    native_background, native_downloads, native_extension_popup, native_extensions, native_popup,
    native_security, native_shield, native_window,
    own_engine::OwnEngine,
    own_looks::{OwnLooks, Sender},
    page_area::Listener,
    tab_engine::{self, TabEngine},
    title_pace::{TITLES_SAVED, ToldTitles, Turns},
    ui::{self, Command, OtherEngine, Panel, State, TabState, ToolbarState},
};
use base64::Engine as _;
use page_bridge::message::Opens;
use rust_browser::{
    background::{Lifecycle, Phase, Protection},
    diagnostics::{self, Code as DiagnosticCode},
    engine_api::{ContentEngine, LoadTarget, NavigationCommand, PageArea},
    layout::{
        FULLSCREEN_NOTICE, Full, LIBRARY_MAX, LIBRARY_MIN, LIBRARY_WIDTH, Layout, fullscreen_host,
        fullscreen_notice_area, layout,
    },
    library::{Action, Data, Filter},
    navigation,
    own_place::{PageMenu, Place, WayOn},
    privacy::{self, ClearRequest, PrivateLease},
    security::{self, Decision},
    settings::{Settings, Theme},
    storage::{self, KeptTab, Snapshot, Store},
    tabs::{ClosedTabs, MAX_TABS, Tab, TabId, Tabs, shown_title},
    test_pages,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

pub use rust_browser::engine_api::PageEvent;
#[derive(Debug)]
pub enum Event {
    /// The uBlock Origin copy that comes with the browser was unpacked (or why not).
    BuiltInUnpacked(Result<PathBuf, String>),
    /// A second launch handed over links or asked for a new window. The UI thread
    /// answers on the channel; the hand-off server waits at most `UI_TIMEOUT`.
    HandOff(
        rust_browser::handoff::Request,
        std::sync::mpsc::SyncSender<rust_browser::handoff::Status>,
    ),
    SuspensionResult {
        id: TabId,
        ticket: u64,
        success: bool,
    },
    PermissionPrompt,
    /// A page took keyboard focus (it was clicked, for example).
    PageFocused(TabId),
    /// An extension operation finished.
    Extension(native_extensions::Reply),
    /// The count of requests extensions stopped changed for a tab.
    Blocked(TabId),
    /// The page an extension popup will act on answered with its document's
    /// `performance.timeOrigin` (`None` if it could not).
    ExtensionPopupTarget(u64, Option<f64>),
    /// An extension popup reported its size or asked to close.
    ExtensionPopup(u64, crate::native_extension_popup::Report),
    /// The one-time toolbar autofill cleanup finished (true when it succeeded).
    ToolbarAutofillCleared(bool),
    EngineCleared {
        startup: bool,
        success: bool,
        ticket: u64,
    },
    /// From a keyboard accelerator: for the window that has focus.
    Command(Command),
    /// From a window's own toolbar.
    WindowCommand(WindowId, Command),
    /// The page of the tab column or the library, by the view's build number, has
    /// loaded.
    SideReady(u64),
    Page(TabId, PageEvent),
    PopupRequested(u64),
    PopupBlocked,
    /// A page asked for a non-HTTP(S) top-level address; its document is unchanged.
    NavigationBlocked(TabId),
    PageClose(TabId),
    Fullscreen(TabId, bool),
    StorageError,
    DiagnosticsUpdated(diagnostics::Report),
    EngineProcess(TabId, crate::native_activity::Failure),
    /// The toolbar view's own WebView2 process failed.
    ToolbarProcess(u64, crate::native_activity::Failure),
    ToolbarResponsive(u64, u64),
    ZoomChanged(TabId),
    FindResult(TabId, bool),
    Library(library_worker::Reply),
    DownloadRequested(u64, TabId),
    DownloadStopped(u64, i32),
    DownloadTick,
    DownloadRejected,
    DownloadDestination(u64, Result<Option<PathBuf>, String>),
    /// An exported bookmarks file was chosen and read (or why not). `None` when
    /// the user cancelled.
    BookmarkFile(Result<Option<Vec<u8>>, String>),
    /// An exported passwords CSV was chosen and read (or why not) for the window
    /// that asked. `None` when the user cancelled.
    PasswordFile(WindowId, Result<Option<Vec<u8>>, String>),
    /// A picture for the new-tab page was chosen and saved (its `data:` URL), or
    /// why not. `None` when the user cancelled.
    WallpaperChosen(Result<Option<String>, String>),
    /// The saved new-tab picture for a window's toolbar (`None`: there is none).
    WallpaperLoaded(WindowId, Option<String>),
    DownloadFinished(u64, Result<PathBuf, String>),
    DownloadRecovery(String),
    /// An own-engine tab's page process sent something.
    OwnPage(TabId),
    /// The network process that fetches for own-engine tabs sent something.
    OwnNetwork,
    /// "Open link in own engine" or "Open page in own engine" was chosen in the menu of
    /// this tab's website.
    OpenInOwnEngine(TabId, Place),
    /// The login helper in a tab's page reported something.
    Forms(TabId, crate::native_forms::Helper),
}

/// Whether a tab showing `tab_url` has gone back to the hidden blank document a
/// new tab starts with (the new-tab page is drawn by the toolbar over it). The
/// mouse's back button does this inside the page, so no host command sees it.
/// Only a way forward proves it was a step back: a tab's initial blank document
/// before its first web load, and the blank tab left by clearing data, are kept.
fn returned_to_new_tab(tab_url: &str, view_url: Option<&str>, forward: bool) -> bool {
    forward
        && view_url == Some("about:blank")
        && !matches!(tab_url, navigation::HOME | "about:blank")
}

/// The view's address a tab takes after a page event, if any. Home shows the new-tab
/// page at once, but the view keeps reporting the site it is leaving until its blank
/// document starts: taking that address would put the hidden blank view in front
/// under the old address, so a second Home was needed. While `leaving_for_home`, no
/// address is taken; it ends when the view reports the blank document.
fn adopted_address(view_url: Option<&str>, leaving_for_home: &mut bool) -> Option<String> {
    let url = view_url?;
    if *leaving_for_home {
        if url == "about:blank" {
            *leaving_for_home = false;
        }
        return None;
    }
    (url.len() <= 8192 && navigation::address(url).as_deref() == Ok(url)).then(|| url.to_owned())
}

/// Said when a feature only the system engine has is asked for without a tab
/// drawn by it.
const NO_SYSTEM_TAB: &str = "This needs a tab showing a website.";

/// The saved title of an own-engine tab that comes back on another page than it shows.
const OWN_ENGINE_TAB: &str = "Own engine";

const VK_F3: u32 = 0x72;

/// What find, zoom and print say where there is no website page to act on.
const NEEDS_WEBSITE_PAGE: &str = "Find, zoom and print require a website page.";

/// Where the toolbar page says that a dropdown or the find bar is, if that can be.
fn clip_area([x, y, width, height]: [f64; 4], radius: f64) -> Option<engine::ClipArea> {
    let is_finite = [x, y, width, height, radius].iter().all(|v| v.is_finite());
    (is_finite && width > 0.0 && height > 0.0).then(|| engine::ClipArea {
        x,
        y,
        width,
        height,
        radius: radius.clamp(0.0, 32.0),
    })
}

/// The address the page's engine reports for it.
fn page_url(engine: &TabEngine) -> Option<String> {
    engine.system().and_then(|engine| engine.view.url().ok())
}

/// What WebView2 reports about the page (fullscreen, media, capture); other
/// engines report none of it.
fn page_activity(engine: &TabEngine) -> Option<&crate::native_activity::Activity> {
    engine.system().map(|engine| engine.activity.as_ref())
}

/// Brings an own-engine tab's address, back/forward state and loading state in
/// line with its page, after a request to open a page or to stop.
fn follow_own_page(tab: &mut rust_browser::tabs::Tab<Page>) {
    let Some(own) = tab.content.engine.own() else {
        return;
    };
    let state = &mut tab.content.state;
    let place = own.place_shown();
    tab.url = place.address();
    state.url = place.text();
    (state.back, state.forward) = own.history();
    if let Some(refusal) = own.refused() {
        tab.title = place.title();
        state.loading = false;
        state.failed = true;
        state.message = refusal.page().title.into();
    } else if own.loading() {
        state.loading = true;
        state.failed = false;
        state.message = "Loading…".into();
    } else if std::mem::take(&mut state.loading) {
        state.message = "Stopped.".into();
        // Nothing was received from the address the tab is at.
        state.failed = !own.has_page();
    }
}

/// Wake a sleeping page. Only the system engine sleeps, so a page drawn by
/// another engine is already awake.
fn resume_page(engine: &TabEngine) -> windows::core::Result<()> {
    match engine.system() {
        Some(engine) => native_background::resume(&engine.view),
        None => Ok(()),
    }
}

fn content_target(url: &str) -> Result<LoadTarget, rust_browser::engine_api::InvalidLocation> {
    if matches!(url, navigation::HOME | "about:blank") {
        Ok(LoadTarget::Blank)
    } else {
        LoadTarget::web(url)
    }
}

/// A closed tab's view stays hidden this long before it is destroyed. Destroying a
/// view that was visible moments earlier can crash the shared WebView2 browser
/// process (measured in VALIDATION.md); 300 ms was the shortest safe delay observed.
const RETIRE_DELAY: Duration = Duration::from_secs(1);
/// How long the page shown before a tab switch stays above the newly selected one.
/// WebView2 puts a view just made visible on screen only with its next frame, while
/// a hidden view disappears at once: hiding the old page straight away left the
/// window showing between the two for a frame (a flicker on every switch).
const HANDOVER: Duration = Duration::from_millis(50);
/// The longest it stays when the new page is an own-engine tab with no picture yet.
const HANDOVER_LONGEST: Duration = Duration::from_millis(500);
/// Hidden views kept for their delay. Closing every possible tab within the delay
/// (holding Ctrl+W, for example) fits; only opening and closing more than this many
/// tabs within one delay destroys the oldest hidden view early. A cap of 16 did that
/// for a 17-tab burst and crashed the engine (measured in VALIDATION.md).
const MAX_RETIRED: usize = MAX_TABS;
/// Automatic engine restarts allowed within `ENGINE_RESTART_WINDOW`.
const MAX_ENGINE_RESTARTS: usize = 3;
/// How long a failed navigation waits for a download request before it is logged.
/// Only the local diagnostic record is delayed; the tab shows the failure at once.
const FAILURE_RECORD_DELAY: Duration = Duration::from_secs(2);
const ENGINE_RESTART_WINDOW: Duration = Duration::from_secs(120);
/// Give a reported unresponsive renderer time to answer before spending a restart.
const TOOLBAR_RESPONSE_GRACE: Duration = Duration::from_secs(5);

/// Monotonic process-local identity, including across private windows and retries.
/// A COM pointer can be reused after retirement and cannot safely identify an event.
fn next_toolbar_source() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Create the trusted toolbar view: local HTML only, no permissions, downloads,
/// navigation, new windows or developer tools, and size-limited IPC commands. Used at
/// startup and to replace the toolbar after its own engine process failed.
fn build_toolbar(
    window: &Window,
    context: &mut WebContext,
    proxy: &EventLoopProxy<Event>,
    private: bool,
    source: u64,
    focused: bool,
    role: ViewRole,
) -> Result<WebView, Box<dyn std::error::Error>> {
    let ipc_proxy = proxy.clone();
    let window_id = window.id();
    // Every trusted view loads the same local document; the fragment names the part
    // it shows. Navigation stays limited to this exact URL.
    let toolbar_url = format!(
        "data:text/html;charset=utf-8;base64,{}{}",
        base64::engine::general_purpose::STANDARD.encode(ui::HTML),
        role.fragment()
    );
    let allowed_url = toolbar_url.clone();
    let toolbar = WebViewBuilder::new_with_web_context(context)
        .with_additional_browser_args("")
        .with_incognito(private)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_url(&toolbar_url)
        // A toolbar that takes focus as it loads brings its window forward.
        .with_focused(focused)
        .with_devtools(false)
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false)
        .with_hotkeys_zoom(false)
        .with_navigation_handler(move |url| url == allowed_url)
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            if request.body().len() <= 16384
                && let Ok(command) = serde_json::from_str::<Command>(request.body())
            {
                let _ = ipc_proxy.send_event(match command {
                    // The toolbar's `Ready` also gives the keyboard to the page.
                    Command::Ready if role != ViewRole::Toolbar => Event::SideReady(source),
                    command => Event::WindowCommand(window_id, command),
                });
            }
        })
        .build_as_child(window)?;
    // The toolbar never saves passwords or fills in forms (WebView2 would offer
    // autofill in the address field by default).
    native_security::apply_forms(&toolbar, false)?;
    if private {
        native_security::verify_private(&toolbar)?;
    }
    engine::accelerators(&toolbar, proxy.clone())?;
    crate::native_activity::watch_toolbar(&toolbar, proxy.clone(), source)?;
    Ok(toolbar)
}

/// The normal profile's vertical-tabs setting, for a private window's layout.
/// Read-only; anything unreadable means the tab strip.
/// Whether native fixtures in this test process run the built-in ad blocker.
#[cfg(test)]
pub(crate) static TEST_BUILT_IN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The normal profile's settings a private window follows, read-only: whether
/// tabs go down the side, whether the built-in ad blocker is on, and the
/// extensions the user added (and has not turned off), which run there too.
fn normal_private_settings(
    session: &std::path::Path,
) -> (bool, bool, Vec<rust_browser::settings::SavedExtension>) {
    storage::load(session).map_or((false, true, Vec::new()), |snapshot| {
        let settings = snapshot.settings;
        (
            settings.vertical_tabs,
            settings.built_in_blocker,
            settings
                .extensions
                .into_iter()
                .filter(|e| !e.built_in && !e.disabled)
                .collect(),
        )
    })
}

/// Which part of the trusted browser document a view shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewRole {
    /// Tabs (horizontal), navigation, address line, menu and full panels.
    Toolbar,
    /// The tab list in a column at the left of the window (vertical tabs).
    Tabs,
    /// Bookmarks, history and downloads in a column beside the page.
    Library,
}

impl ViewRole {
    fn fragment(self) -> &'static str {
        match self {
            Self::Toolbar => "",
            Self::Tabs => "#tabs",
            Self::Library => "#library",
        }
    }
}

/// A trusted view beside the page (the tab column or the library). Built like the
/// toolbar, with the same restrictions, and hidden rather than destroyed when unused.
struct SideView {
    view: WebView,
    source: u64,
    last_render: RefCell<String>,
}

/// An extension's popup page open under the shield (see `native_extension_popup`).
struct ExtensionPopup {
    ticket: u64,
    extension: String,
    /// The tab it acts on; switching tabs closes it.
    tab: TabId,
    address: String,
    /// The right edge and top it hangs from, in the window's logical pixels.
    anchor: (f64, f64),
    /// Built once the page answered which document it shows.
    view: Option<WebView>,
    shown: bool,
}

/// Put `window` in or out of borderless full screen on its monitor. The frame flag
/// goes first, so even a maximized window covers the whole monitor, taskbar included.
fn set_window_fullscreen(window: &Window, on: bool) {
    crate::native_window::set_fullscreen_frame(window, on);
    window.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
}

/// After a dropdown opens, page focus events this recent come from the browser
/// moving focus as the previous dropdown closed, not from a press on the page.
const MENU_FOCUS_GRACE: Duration = Duration::from_millis(400);

/// The toolbar keeps failing (or cannot be rebuilt): the window can no longer be
/// controlled, so say so once in a native dialog. Tabs are already saved.
fn toolbar_unrecoverable(window: &Window) {
    #[cfg(not(test))]
    {
        let owner = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => 0,
        };
        // SAFETY: a static message owned by this process's own live window.
        unsafe {
            use windows::{
                Win32::{
                    Foundation::HWND,
                    UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
                },
                core::w,
            };
            let _ = MessageBoxW(
                Some(HWND(owner as *mut _)),
                w!(
                    "The browser toolbar keeps stopping and was not restarted again.\n\nClose and reopen Rust Browser. Open tabs are saved."
                ),
                w!("Rust Browser"),
                MB_ICONERROR | MB_OK,
            );
        }
    }
    #[cfg(test)]
    let _ = window;
}

/// Percent-encode a URI query component (RFC 3986 unreserved characters kept).
fn escape_component(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Settings URIs the browser asked to open, instead of opening them in tests.
    pub(crate) static OPENED_SETTINGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Ask Windows to open an `ms-settings:` page. Only fixed Settings URIs reach here.
fn launch_settings(uri: &str) -> bool {
    if !uri.starts_with("ms-settings:defaultapps") {
        return false;
    }
    #[cfg(test)]
    {
        OPENED_SETTINGS.with(|opened| opened.borrow_mut().push(uri.to_string()));
        true
    }
    #[cfg(not(test))]
    // SAFETY: owned wide strings; no window handle is needed for a URI.
    unsafe {
        use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let result = ShellExecuteW(
            None,
            &windows::core::HSTRING::from("open"),
            &windows::core::HSTRING::from(uri),
            None,
            None,
            SW_SHOWNORMAL,
        );
        result.0 as isize > 32
    }
}

/// A browser window with the application icon (taskbar and Alt+Tab included).
/// `active` false shows it without taking focus, as for restored background windows.
fn new_native_window(
    event_loop: &ActiveEventLoop,
    active: bool,
) -> Result<Window, winit::error::OsError> {
    use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
    let icon =
        winit::window::Icon::from_resource(1, Some(winit::dpi::PhysicalSize::new(32, 32))).ok();
    let window = event_loop.create_window(
        Window::default_attributes()
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_title("Rust Browser")
            .with_inner_size(LogicalSize::new(1200.0, 820.0))
            .with_min_inner_size(LogicalSize::new(560.0, 320.0))
            .with_active(active),
    )?;
    // Without it only the top edge (the toolbar's strip) resizes the window.
    crate::native_window::enable_edge_resize(&window);
    Ok(window)
}

/// What brings `tab` back, in the engine it is in or, for a new-tab page in the place of
/// an own-engine tab, was in.
fn kept_tab(tab: &Tab<Page>) -> KeptTab {
    let own = tab.content.engine.own().map(|own| own.place_shown());
    match own.or_else(|| tab.content.stands_for.clone()) {
        Some(place) => KeptTab::Own(place),
        None => KeptTab::System(tab.url.clone()),
    }
}

/// How a window is named in notices: its selected tab's title or address.
fn window_label(window: &WindowState) -> String {
    let name = window
        .tabs
        .active()
        .map(|tab| {
            if tab.title.trim().is_empty() {
                tab.url.as_str()
            } else {
                tab.title.as_str()
            }
        })
        .unwrap_or("New tab");
    let mut label: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    if name.chars().count() > 40 {
        label.push('…');
    }
    format!("\"{label}\"")
}

/// The notice shown when windows are left out of the saved session.
fn unsaved_notice(labels: &[String]) -> String {
    let (count, them) = if labels.len() == 1 {
        ("1 window".to_string(), "It stays")
    } else {
        (format!("{} windows", labels.len()), "They stay")
    };
    format!(
        "{count} will not be restored next time because the saved session would be larger than 1 MiB: {}. {them} open now; close some tabs to save every window.",
        labels.join(", ")
    )
}

/// The tab with `id` in whichever window holds it (tab IDs are process-wide).
fn tab_in(windows: &mut [WindowState], id: TabId) -> Option<&mut rust_browser::tabs::Tab<Page>> {
    windows
        .iter_mut()
        .find_map(|window| window.tabs.get_mut(id))
}

/// Bound automatic restarts so a persistently crashing engine cannot loop.
fn admit_engine_restart(history: &mut Vec<Instant>, now: Instant) -> bool {
    history.retain(|at| now.duration_since(*at) < ENGINE_RESTART_WINDOW);
    if history.len() >= MAX_ENGINE_RESTARTS {
        return false;
    }
    history.push(now);
    true
}

fn http_status_message(code: u16) -> String {
    let meaning = match code {
        400 => "the request was not understood",
        401 | 407 => "authentication is required",
        403 => "access is not allowed",
        404 | 410 => "the page was not found",
        408 | 504 => "the website took too long",
        429 => "too many requests were sent; wait before retrying",
        500..=599 => "the website has a problem; retry later",
        _ => "the request was refused",
    };
    format!("The website answered with HTTP {code}: {meaning}.")
}

struct Page {
    engine: TabEngine,
    state: State,
    lifecycle: Lifecycle,
    opener: Option<TabId>,
    /// Home was chosen and the view has not reached its blank document yet.
    leaving_for_home: bool,
    /// The own engine's page that could not open here again. While this new-tab page is
    /// left as it is, that page is what the tab is saved, copied and reopened as.
    stands_for: Option<Place>,
    /// What the login helper found on the page.
    forms: Forms,
}

/// What the login helper found on a tab's page.
#[derive(Default)]
struct Forms {
    /// The page has a login form.
    login: bool,
    /// The helper's script world in the page, to fill into.
    context: Option<i64>,
    /// Usernames saved for the page's origin.
    logins: Vec<String>,
}

/// A submitted login the browser offers to save. Its password is kept in
/// memory only until the user answers, the tab closes or five minutes pass.
struct Offer {
    id: u64,
    tab: TabId,
    origin: String,
    host: String,
    username: String,
    password: String,
    /// A different password is saved for this username.
    update: bool,
    at: Instant,
}

/// The longest a new view's first page waits for the login helper.
const HELPER_WAIT: Duration = Duration::from_secs(2);

/// How long an unanswered offer to save a login is kept.
const OFFER_LIFETIME: Duration = Duration::from_secs(300);

/// Shown once to a profile that had "Save and fill passwords" on before
/// Rust Browser kept its own logins (ADR 0001).
pub const OWN_LOGINS_NOTICE: &str = "Passwords are now saved by Rust Browser itself. Passwords WebView2 saved before cannot be moved: if they are synced to Microsoft Edge, export them there, or save them again when you next sign in.";
struct Clearing {
    failed: bool,
    ticket: u64,
    request: ClearRequest,
    revision: u64,
    library_done: bool,
    engine_done: bool,
    started: Instant,
    started_native: bool,
    results: Vec<String>,
}

// Drop views before contexts and the parent window. Store flushes and releases its lock last.
/// One normal (or private) browser window: its native window, trusted toolbar and
/// tabs. Profile-wide services live in `Session`.
struct WindowState {
    tabs: Tabs<Page>,
    /// Hidden views of closed tabs awaiting destruction, oldest first.
    retired: Vec<(Instant, Page)>,
    closed: ClosedTabs<KeptTab>,
    toolbar: WebView,
    toolbar_source: u64,
    toolbar_alert_shown: bool,
    toolbar_probe: Option<(Instant, u64)>,
    toolbar_checks: u64,
    #[cfg(test)]
    toolbar_alerts: usize,
    /// A failed toolbar view, hidden and kept for `RETIRE_DELAY` like a closed tab.
    retired_toolbar: Option<(Instant, WebView)>,
    /// The tab whose page view is shown (`None` while a panel covers the page).
    shown_page: Option<TabId>,
    /// The page shown before the last tab switch, kept visible above the new one
    /// at least until this time (see `HANDOVER` and `HANDOVER_LONGEST`).
    outgoing: Option<(Instant, TabId)>,
    toolbar_restarts: Vec<Instant>,
    /// Recent rebuilds of the tab column and of the library column, bounded like
    /// the toolbar's.
    side_restarts: [Vec<Instant>; 2],
    window: Window,
    notice: String,
    /// The text of the last notice shown as information (see `inform`). A notice
    /// is information only while it is exactly this text; any other reads as a
    /// problem, which is the safe default for the many places that report one.
    info_notice: String,
    panel: Option<Panel>,
    fullscreen: Option<TabId>,
    /// Until when the fullscreen page's host is named at the top of the screen.
    /// The toolbar view shows only that notice then, clipped and above the page.
    fullscreen_notice: Option<(Instant, String)>,
    focus_pending: bool,
    /// A dropdown is open. Over a webpage the toolbar covers its column but is
    /// clipped to the chrome and the dropdown, so the live page keeps running
    /// and stays usable around it.
    menu_open: bool,
    /// Where the open dropdown is drawn (logical pixels in the toolbar view),
    /// once the toolbar has placed it.
    menu_area: Option<engine::ClipArea>,
    /// The tab whose find bar the toolbar page was last told to show.
    find_shown: Cell<Option<TabId>>,
    /// Where it is drawn, once the toolbar has placed it.
    find_area: Cell<Option<engine::ClipArea>>,
    /// When the open dropdown opened. Closing the previous one hands focus back to
    /// the page, and that page's focus event can arrive just after a new dropdown
    /// opened; it must not close the new one.
    menu_opened_at: Option<Instant>,
    /// What the menu opened last over an own-engine page is about, and the tab it is of.
    /// Kept until an item is chosen or the next such menu opens.
    page_menu: Option<(TabId, PageMenu)>,
    /// The own-engine page that Ctrl+P was last pressed on. The button beside the notice
    /// about it is there only while its tab is selected and at that page.
    not_printed: Option<(TabId, Place)>,
    /// An extension's own popup, open under the shield.
    extension_popup: Option<ExtensionPopup>,
    /// When focus leaving a popup closed it, and whose it was: the press on the
    /// shield that took the focus must not open it again.
    popup_blurred: Option<(Instant, String)>,
    /// Closed popup views, hidden and kept for `RETIRE_DELAY` like closed tabs.
    retired_popups: Vec<(Instant, WebView)>,
    /// The ticket of the last popup opened in this window: a website it asked
    /// to open arrives here even if the popup closed first.
    last_popup: u64,
    /// The vertical tab column, once vertical tabs were used in this window.
    tabs_view: Option<SideView>,
    /// The library column, once it was opened in this window.
    library_view: Option<SideView>,
    /// What the library column shows (bookmarks, history or downloads), if open.
    library_panel: Option<Panel>,
    /// The library column's width; this window and this session only.
    library_width: f64,
    chrome_height: f64,
    last_render: RefCell<String>,
    last_title: RefCell<String>,
    /// What the toolbar and the window's title bar say of its tabs' titles.
    told_titles: RefCell<ToldTitles>,
    native_theme: Cell<Option<Theme>>,
}

/// One browser profile in this process: its lock, store, services and windows.
/// It dereferences to the window currently being handled (`current`), so window
/// state is reached as before; events select their window first.
struct Session {
    // First field: window views drop before the contexts and workers below.
    windows: Vec<WindowState>,
    current: usize,
    /// One allocator for every window, so a tab ID names one tab in one window.
    tab_ids: Rc<std::cell::Cell<TabId>>,
    /// Native window IDs, most recently focused first.
    focus_order: Vec<WindowId>,
    /// Windows closed while others stay open: hidden now, destroyed after
    /// `RETIRE_DELAY`, like closed tabs.
    closing_windows: Vec<(Instant, WindowState)>,
    /// The tabs and pins of windows closed this session, newest first, for
    /// "Reopen closed window". In memory only, like closed tabs.
    closed_windows: Vec<storage::WindowSnapshot>,
    /// Other windows of the restored session, opened once the first one exists.
    pending_restore: Vec<storage::WindowSnapshot>,
    content_context: WebContext,
    toolbar_context: WebContext,
    proxy: EventLoopProxy<Event>,
    settings: Settings,
    library_data: Data,
    filter: Filter,
    /// The bookmark folder an open bookmarks-bar dropdown shows.
    menu_folder: Option<i64>,
    revision: u64,
    run_id: String,
    downloads: native_downloads::Shared,
    library: Worker,
    diagnostics: diagnostics::Recorder,
    diagnostic_warning_shown: bool,
    store: Option<Store>,
    permissions: native_security::Shared,
    popups: native_popup::Shared,
    /// The content browser process ended; views are rebuilt on the next idle turn.
    engine_lost: bool,
    /// What own-engine tabs share, made when the first one opens.
    own_engine: Option<OwnEngine>,
    /// [`Session::own_engine_on`], for the menus of the views that websites are in.
    own_engine_offered: Rc<std::cell::Cell<bool>>,
    own_looks: OwnLooks,
    engine_restarts: Vec<Instant>,
    /// Receives links from later launches (normal windows only).
    handoff: Option<crate::native_handoff::Server>,
    /// Failed navigations not yet written to diagnostics. A navigation that becomes a
    /// download ends as "aborted" shortly before its download request arrives.
    unrecorded_failures: Vec<(Instant, TabId)>,
    profile: PathBuf,
    /// This process's profile (`profiles::DEFAULT_ID` or `p<n>`).
    profile_id: String,
    /// The Default profile's folder, which holds the list of profiles.
    profiles_root: PathBuf,
    /// The list of profiles as last read (other profiles may change it).
    profiles: rust_browser::profiles::Registry,
    /// Other profiles that had a window open when the list was last read.
    profiles_open: Vec<String>,
    private: bool,
    ready: bool,
    clearing: Option<Clearing>,
    next_clear: u64,
    permission_lockout: bool,
    started: Instant,
    next_background: Instant,
    last_background: Instant,
    last_snapshot: RefCell<Option<Snapshot>>,
    /// For saving when nothing but titles changed.
    titles_saved: Turns,
    /// How often the toolbar was told something new, and how often a session was given to
    /// be saved.
    #[cfg(test)]
    told_and_saved: Cell<[usize; 2]>,
    /// Windows left out of the last save because of the size limit, already
    /// announced to the user (so the notice is shown once).
    unsaved_windows: Vec<WindowId>,
    /// A folder being added as an extension, with its manifest version.
    pending_extension: Option<(PathBuf, String, bool)>,
    /// The user's extensions as WebView2 last reported them (website profile).
    extensions: Vec<native_extensions::Info>,
    /// Whether `extensions` has been read from WebView2 since startup.
    extensions_listed: bool,
    /// Where the built-in uBlock Origin is unpacked (in the normal profile).
    built_in_folder: PathBuf,
    /// Its unpacked folder, once ready this session.
    built_in_path: Option<PathBuf>,
    /// The built-in uBlock Origin is being added to WebView2.
    built_in_adding: bool,
    /// Private windows: its extension ID once added to this window's profile.
    built_in_private: Option<String>,
    /// Why the built-in ad blocker is not running, if it failed.
    built_in_error: Option<String>,
    /// Each added extension's toolbar-button page, read from its manifest once
    /// per session (`None` when it has none).
    extension_popups: std::collections::HashMap<String, Option<String>>,
    /// The last extension popup ticket handed out (in every window).
    popup_tickets: u64,
    /// This profile's own logins, read when first needed. Not kept while its
    /// file cannot be read, so the file is never replaced.
    logins: Option<rust_browser::login_store::LoginStore>,
    /// Why this profile's logins could not be read, once they could not: the
    /// file is not read again until passwords are cleared.
    logins_failed: Option<String>,
    /// A submitted login waiting for the user's answer.
    offer: Option<Offer>,
    /// The last offer number handed out.
    offers: u64,
    /// How the last passwords import ended, for Settings.
    password_import: Option<rust_browser::password_import::Outcome>,
    /// The file the next passwords import takes instead of asking (tests only).
    #[cfg(test)]
    picked_passwords: Option<PathBuf>,
    /// The last `native_extensions::installed` answer (tests only).
    #[cfg(test)]
    extension_probe: Option<Result<Vec<native_extensions::Info>, String>>,
    /// The last answer WebView2 gave to adding an extension (tests only).
    #[cfg(test)]
    extension_added: Option<Result<String, String>>,
    /// Toolbar views the one-time autofill cleanup was asked to clear.
    #[cfg(test)]
    toolbar_autofill_clears: Vec<usize>,
    // Last field: native views/contexts and workers must release before cleanup.
    _private_lease: Option<PrivateLease>,
}

impl Session {
    /// Handle the next event for the window `id`. False if no such window.
    fn select_window(&mut self, id: WindowId) -> bool {
        match self.windows.iter().position(|w| w.window.id() == id) {
            Some(index) => {
                self.current = index;
                true
            }
            None => false,
        }
    }
    /// Handle the next event for the window that holds tab `id`.
    fn select_tab(&mut self, id: TabId) -> bool {
        match self
            .windows
            .iter()
            .position(|w| w.tabs.items.iter().any(|t| t.id == id))
        {
            Some(index) => {
                self.current = index;
                true
            }
            None => false,
        }
    }
    /// Handle the next event for the window whose toolbar build is `source`.
    fn select_toolbar(&mut self, source: u64) -> bool {
        match self.windows.iter().position(|w| w.toolbar_source == source) {
            Some(index) => {
                self.current = index;
                true
            }
            None => false,
        }
    }
    /// Tell a profile that had "Save and fill passwords" on before Rust Browser
    /// kept its own logins that its old passwords stay behind. Once per
    /// profile: the flag is set for every profile at its first start.
    fn explain_own_logins_once(&mut self) {
        if self.private || self.settings.own_logins_explained {
            return;
        }
        self.settings.own_logins_explained = true;
        if self.settings.save_passwords {
            self.inform(OWN_LOGINS_NOTICE.into());
        }
        self.persist();
    }

    /// This profile's own logins, read from its folder the first time.
    fn login_store(
        &mut self,
    ) -> Result<&mut rust_browser::login_store::LoginStore, Box<dyn std::error::Error>> {
        if self.private {
            return Err("Private windows never save passwords.".into());
        }
        if let Some(error) = &self.logins_failed {
            return Err(error.clone().into());
        }
        if self.logins.is_none() {
            match rust_browser::login_store::LoginStore::open(&self.profile) {
                Ok(store) => self.logins = Some(store),
                Err(error @ rust_browser::login_store::StoreError::Damaged) => {
                    // Said once, as a problem; later uses fail quietly with
                    // the same reason instead of reading the file again.
                    let error = error.to_string();
                    self.notice.clone_from(&error);
                    self.logins_failed = Some(error.clone());
                    return Err(error.into());
                }
                Err(error) => return Err(error.into()),
            }
        }
        self.logins
            .as_mut()
            .ok_or_else(|| "Saved passwords could not be read.".into())
    }

    /// What the login helper in tab `id` reported. A message counts only while
    /// the tab's view still shows the origin it names.
    fn forms_heard(&mut self, id: TabId, heard: crate::native_forms::Helper) {
        use crate::native_forms::Helper;
        use rust_browser::forms::Message;
        let (context, text) = match heard {
            Helper::Message { context, text } => (context, text),
            Helper::Registered | Helper::Refused(_) => {
                // The view's first page waited for this; a refused helper
                // leaves the page without saving logins.
                if let Some(engine) = self
                    .tabs
                    .items
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.content.engine.system())
                    && engine.release().is_err()
                {
                    self.notice = "The page could not load.".into();
                }
                return;
            }
        };
        if self.private {
            return;
        }
        let Some(message) = rust_browser::forms::read(&text) else {
            return;
        };
        let save = self.settings.save_passwords;
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let shown =
            page_url(&tab.content.engine).and_then(|url| rust_browser::logins::origin(&url));
        if shown.as_deref() != Some(message.origin()) {
            return;
        }
        match message {
            Message::Fields { origin, login, .. } => {
                tab.content.forms.login = login;
                tab.content.forms.context = Some(context);
                if login && save {
                    let logins = self
                        .login_store()
                        .map(|store| store.usernames(&origin))
                        .unwrap_or_default();
                    if let Some(tab) = self.tabs.get_mut(id) {
                        tab.content.forms.logins = logins;
                    }
                }
            }
            Message::Login {
                origin,
                username,
                password,
            } => {
                if !save || self.settings.password_never_sites.contains(&origin) {
                    return;
                }
                // A login already saved as it is is not offered again; one
                // whose password cannot be read is offered, and saving says why.
                let saved = self
                    .login_store()
                    .ok()
                    .map(|store| store.password(&origin, &username));
                let update = match saved {
                    Some(Ok(Some(known))) if known == password => {
                        if self.offer.as_ref().is_some_and(|o| o.tab == id) {
                            self.offer = None;
                        }
                        return;
                    }
                    Some(Ok(Some(_))) => true,
                    _ => false,
                };
                let host = url::Url::parse(&origin)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| origin.clone());
                self.offers += 1;
                self.offer = Some(Offer {
                    id: self.offers,
                    tab: id,
                    origin,
                    host,
                    username,
                    password,
                    update,
                    at: Instant::now(),
                });
            }
            // Contact details stay with WebView2's own autofill on Windows.
            Message::Contact { .. } => return,
        }
        self.render();
    }

    /// The user answered the offer to save a login.
    fn answer_offer(
        &mut self,
        id: u64,
        answer: ui::OfferAnswer,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Some(offer) = self.offer.take_if(|o| o.id == id) else {
            return Ok(());
        };
        let answered = match answer {
            ui::OfferAnswer::NotNow => Ok(()),
            ui::OfferAnswer::Never => self.never_offer(&offer),
            ui::OfferAnswer::Save => self.save_offer(&offer),
        };
        if answered.is_err() {
            // Keep the offer, so the user can choose again.
            self.offer = Some(offer);
        }
        answered
    }

    /// Never offer to save passwords for the offer's site again.
    fn never_offer(&mut self, offer: &Offer) -> Result<(), Box<dyn std::error::Error>> {
        let never = &mut self.settings.password_never_sites;
        if !never.contains(&offer.origin) {
            if never.len() >= rust_browser::settings::MAX_PAUSED_SITES {
                return Err("Too many sites never save passwords.".into());
            }
            never.push(offer.origin.clone());
        }
        self.persist();
        self.inform(format!(
            "Rust Browser will not offer to save passwords for {}.",
            offer.host
        ));
        Ok(())
    }

    /// Save the offered login, and let every open page of its site fill it.
    fn save_offer(&mut self, offer: &Offer) -> Result<(), Box<dyn std::error::Error>> {
        self.login_store()?
            .save(&offer.origin, &offer.username, &offer.password)?;
        for window in &mut self.windows {
            for tab in &mut window.tabs.items {
                let forms = &mut tab.content.forms;
                if rust_browser::logins::origin(&tab.url).as_deref() == Some(&offer.origin)
                    && !forms.logins.contains(&offer.username)
                {
                    forms.logins.push(offer.username.clone());
                    forms.logins.sort();
                }
            }
        }
        self.send_logins(None);
        self.inform(format!("Password saved for {}.", offer.host));
        Ok(())
    }

    /// Import the logins of an exported passwords CSV and show how it went, in
    /// Settings or, when the window that asked shows something else, as a notice.
    fn import_passwords(&mut self, read: Result<Option<Vec<u8>>, String>) {
        let imported = match read {
            Ok(None) => return,
            Ok(Some(bytes)) => self.add_logins(&bytes).map_err(|e| e.to_string()),
            Err(error) => Err(error),
        };
        use rust_browser::password_import::Outcome;
        let outcome = match imported {
            Ok(report) => {
                let turned_on = report.added > 0 && !self.settings.save_passwords;
                if turned_on {
                    self.settings.save_passwords = true;
                    // Its passwords are Rust Browser's own already.
                    self.settings.own_logins_explained = true;
                    self.persist();
                }
                if report.added > 0 {
                    self.refresh_logins();
                    self.send_logins(None);
                }
                Outcome::finished(&report, turned_on)
            }
            Err(error) => Outcome::refused(error),
        };
        if self.panel != Some(Panel::Settings) {
            if outcome.error.is_some() {
                self.notice = outcome.notice();
            } else {
                self.inform(outcome.notice());
            }
        }
        self.password_import = Some(outcome);
    }

    /// Save the logins of a passwords CSV that this profile does not have yet,
    /// in one write.
    fn add_logins(
        &mut self,
        bytes: &[u8],
    ) -> Result<rust_browser::password_import::Report, Box<dyn std::error::Error>> {
        use rust_browser::password_import::{Saved, plan};
        let known = self.login_store()?.list();
        let saved: Vec<Saved> = known
            .iter()
            .map(|(origin, username)| Saved { origin, username })
            .collect();
        let (logins, report) = plan(
            bytes,
            &saved,
            &self.settings.password_never_sites,
            rust_browser::logins::MAX_PER_SITE,
        )
        .map_err(|error| error.message())?;
        self.login_store()?.save_all(&logins)?;
        Ok(report)
    }

    /// Let every open sign-in page fill the logins its site has now.
    fn refresh_logins(&mut self) {
        // Taken out while the tabs are changed; put back below.
        let Some(store) = self.logins.take() else {
            return;
        };
        for tab in self.windows.iter_mut().flat_map(|w| &mut w.tabs.items) {
            if tab.content.forms.login
                && let Some(origin) = rust_browser::logins::origin(&tab.url)
            {
                tab.content.forms.logins = store.usernames(&origin);
            }
        }
        self.logins = Some(store);
    }

    /// Give Settings the Passwords list as it is now: in `window`, which asked, or
    /// in every window that shows it, after a change.
    fn send_logins(&mut self, window: Option<WindowId>) {
        let wanted = |w: &WindowState| {
            w.panel == Some(Panel::Settings) && window.is_none_or(|id| id == w.window.id())
        };
        if self.private || !self.windows.iter().any(wanted) {
            return;
        }
        let logins = self
            .login_store()
            .map(|store| store.list())
            .map_err(|error| error.to_string());
        let script = ui::logins_script(logins);
        for window in &self.windows {
            if wanted(window) {
                let _ = window.toolbar.evaluate_script(&script);
            }
        }
    }

    /// Show one saved password in the Settings that asked for it.
    fn show_login(&mut self, login: &ui::LoginId) -> Result<(), Box<dyn std::error::Error>> {
        let password = self
            .login_store()?
            .password(&login.origin, &login.username)?
            .ok_or("That password is no longer saved.")?;
        self.toolbar
            .evaluate_script(&ui::password_script(login, &password))?;
        Ok(())
    }

    /// Delete one saved login, and stop offering it on open sign-in pages.
    fn delete_login(&mut self, login: &ui::LoginId) -> Result<(), Box<dyn std::error::Error>> {
        self.login_store()?.delete(&login.origin, &login.username)?;
        self.refresh_logins();
        self.send_logins(None);
        Ok(())
    }

    /// Fill the selected tab's login form with the saved login of `username`,
    /// the user's choice in the toolbar.
    fn fill_login(&mut self, username: &str) -> Result<(), Box<dyn std::error::Error>> {
        let tab = self.tabs.active().ok_or("No tab is open.")?;
        let origin = page_url(&tab.content.engine)
            .and_then(|url| rust_browser::logins::origin(&url))
            .ok_or("This page cannot be filled.")?;
        let forms = &tab.content.forms;
        if !self.settings.save_passwords || !forms.logins.iter().any(|u| u == username) {
            return Err("No password is saved for that username here.".into());
        }
        let password = self
            .login_store()?
            .password(&origin, username)?
            .ok_or("That password is no longer saved.")?;
        let tab = self.tabs.active().ok_or("No tab is open.")?;
        let engine = tab.content.engine.system();
        let (Some(engine), Some(context)) = (engine, tab.content.forms.context) else {
            return Err("This page cannot be filled.".into());
        };
        let worlds = engine.forms.as_ref().ok_or("This page cannot be filled.")?;
        crate::native_forms::fill_login(&engine.view, worlds, context, username, &password)?;
        Ok(())
    }

    /// The password panel's view of the selected tab, when it has something
    /// to show.
    fn password_state<'a>(
        &'a self,
        active: &'a rust_browser::tabs::Tab<Page>,
        host: &'a Option<String>,
    ) -> Option<ui::PasswordState<'a>> {
        if self.private || !self.settings.save_passwords {
            return None;
        }
        let offer = self.offer.as_ref().filter(|o| o.tab == active.id);
        let host = offer.map(|o| o.host.as_str()).or(host.as_deref())?;
        let forms = &active.content.forms;
        Some(ui::PasswordState {
            host,
            offer: offer.map(|o| ui::PasswordOffer {
                id: o.id,
                username: &o.username,
                update: o.update,
            }),
            logins: if forms.login { &forms.logins } else { &[] },
            contact: false,
        })
    }

    /// Remove the toolbar profile's leftover form data once (before 0.19 WebView2
    /// had autofill on in the address field). Only the toolbar profile, only
    /// general autofill; a failure is retried at the next start.
    fn clear_toolbar_autofill_once(&mut self) {
        if self.private || self.settings.toolbar_autofill_cleared {
            return;
        }
        let toolbar = &self.windows[0].toolbar;
        #[cfg(test)]
        self.toolbar_autofill_clears
            .push(
                windows::core::Interface::as_raw(&wry::WebViewExtWindows::webview(toolbar))
                    as usize,
            );
        if native_security::clear_toolbar_autofill(toolbar, self.proxy.clone()).is_err() {
            self.diagnostics.record(DiagnosticCode::CommandFailed);
        }
    }

    /// Open the library column beside the page, showing `panel`, and move keyboard
    /// focus into it. The page stays visible and usable.
    fn open_library(&mut self, panel: Panel) -> Result<(), Box<dyn std::error::Error>> {
        // A full panel would hide the column; leave it for the library.
        if self.panel.is_some() {
            self.panel = None;
        }
        self.ensure_side(ViewRole::Library)?;
        self.windows[self.current].library_panel = Some(panel);
        self.filter = Filter::default();
        self.activate()?;
        self.library_action(Action::Refresh)?;
        self.render();
        if let Some(side) = &self.windows[self.current].library_view {
            side.view.focus()?;
        }
        Ok(())
    }

    /// Show or hide the tab column of the window being handled, following the
    /// setting. The column is created the first time it is needed.
    fn sync_vertical_tabs(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if self.settings.vertical_tabs {
            self.ensure_side(ViewRole::Tabs)?;
        }
        self.resize()?;
        self.render();
        Ok(())
    }

    /// Create the side view for `role` in the window being handled, if missing.
    fn ensure_side(&mut self, role: ViewRole) -> Result<(), Box<dyn std::error::Error>> {
        let present = match role {
            ViewRole::Tabs => self.windows[self.current].tabs_view.is_some(),
            ViewRole::Library => self.windows[self.current].library_view.is_some(),
            ViewRole::Toolbar => true,
        };
        if present {
            return Ok(());
        }
        let source = next_toolbar_source();
        let view = build_toolbar(
            &self.windows[self.current].window,
            &mut self.toolbar_context,
            &self.proxy,
            self.private,
            source,
            false,
            role,
        )?;
        view.set_visible(false)?;
        let side = Some(SideView {
            view,
            source,
            last_render: RefCell::new(String::new()),
        });
        match role {
            ViewRole::Tabs => self.windows[self.current].tabs_view = side,
            ViewRole::Library => self.windows[self.current].library_view = side,
            ViewRole::Toolbar => {}
        }
        Ok(())
    }

    /// A side view's page has loaded: have it sent the state again, as anything
    /// sent before may have been lost. The keyboard stays where it is, because
    /// the person may already be using the library, or something else since.
    fn side_ready(&mut self, source: u64) {
        for window in &self.windows {
            for side in [&window.tabs_view, &window.library_view]
                .into_iter()
                .flatten()
                .filter(|side| side.source == source)
            {
                side.last_render.borrow_mut().clear();
            }
        }
    }

    /// A side view's own engine process failed: rebuild that view in its window.
    /// Returns whether `source` named a side view.
    fn side_failed(&mut self, source: u64) -> bool {
        let found = self.windows.iter().enumerate().find_map(|(index, w)| {
            if w.tabs_view.as_ref().is_some_and(|v| v.source == source) {
                Some((index, ViewRole::Tabs))
            } else if w.library_view.as_ref().is_some_and(|v| v.source == source) {
                Some((index, ViewRole::Library))
            } else {
                None
            }
        });
        let Some((index, role)) = found else {
            return false;
        };
        self.current = index;
        self.diagnostics.record(DiagnosticCode::ToolbarFailed);
        match role {
            ViewRole::Tabs => self.windows[index].tabs_view = None,
            ViewRole::Library => self.windows[index].library_view = None,
            ViewRole::Toolbar => {}
        }
        // The view may have taken the keyboard with it.
        if native_window::no_keyboard_focus() {
            let _ = self.focus_active();
        }
        // A column that keeps failing is not rebuilt again: the window falls back
        // to the tab strip, or closes the library.
        let budget = &mut self.windows[index].side_restarts[usize::from(role == ViewRole::Library)];
        if !admit_engine_restart(budget, Instant::now()) {
            if role == ViewRole::Library {
                self.windows[index].library_panel = None;
            }
            self.notice = "A browser panel keeps stopping and was not restarted again. Restart Rust Browser; open tabs are saved.".into();
            let _ = self.resize();
            return true;
        }
        if self.ensure_side(role).is_err() {
            self.notice = "A browser panel stopped and could not be restarted. Restart Rust Browser; open tabs are saved.".into();
        }
        let _ = self.resize();
        true
    }

    /// Pages count the requests extensions stop only in normal windows and only
    /// once the user added an extension: the engine's network events cost a little
    /// on every request. The built-in uBlock Origin does not count: WebView2
    /// reports the requests it stops (Manifest V2 `webRequest`) as ordinary
    /// cancelled loads, which pages also cause, so they cannot be told apart.
    /// The selected tab's system engine, or else any tab's: it also stands for
    /// the profile in WebView2 calls about extensions and stored data, which an
    /// own-engine tab cannot make.
    fn active_system(&self) -> Option<&Engine> {
        self.tabs
            .active()
            .and_then(|tab| tab.content.engine.system())
            .or_else(|| {
                self.windows
                    .iter()
                    .flat_map(|window| &window.tabs.items)
                    .find_map(|tab| tab.content.engine.system())
            })
    }

    fn counts_blocked(&self) -> bool {
        !self.private
            && self.settings.extensions.iter().any(|e| !e.built_in)
            && self.settings.count_blocked
    }

    /// Stop counting in every open page and remove the listener.
    fn stop_counting_everywhere(&self) {
        for tab in self.windows.iter().flat_map(|w| &w.tabs.items) {
            if let Some(engine) = tab.content.engine.system() {
                let _ = native_shield::stop(&engine.view, &engine.blocked);
            }
        }
    }

    /// Start counting in every open page (after the first extension is added).
    fn count_blocked_everywhere(&self) {
        if !self.counts_blocked() {
            return;
        }
        for window in &self.windows {
            for tab in &window.tabs.items {
                let Some(engine) = tab.content.engine.system() else {
                    continue;
                };
                let _ = native_shield::watch(
                    &engine.view,
                    engine.blocked.clone(),
                    self.proxy.clone(),
                    tab.id,
                );
            }
        }
    }

    /// Ask WebView2 for the state of the user's extensions.
    fn refresh_extensions(&mut self) {
        if self.private {
            return;
        }
        // Extensions added before 0.21 did not record whether they ask to block
        // requests; their folder's manifest (at most 1 MiB each) is read once.
        let mut learned = false;
        for saved in &mut self.settings.extensions {
            if saved.blocks.is_none() {
                saved.blocks =
                    native_extensions::folder_asks_to_block(std::path::Path::new(&saved.folder));
                learned |= saved.blocks.is_some();
            }
        }
        if learned {
            self.persist();
        }
        // Each extension's popup page, read once per session from its manifest.
        for saved in &self.settings.extensions {
            if !self.extension_popups.contains_key(&saved.id) {
                self.extension_popups.insert(
                    saved.id.clone(),
                    native_extensions::folder_popup(std::path::Path::new(&saved.folder)),
                );
            }
        }
        let saved = &self.settings.extensions;
        self.extension_popups
            .retain(|id, _| saved.iter().any(|e| &e.id == id));
        let ids = self
            .settings
            .extensions
            .iter()
            .map(|e| e.id.clone())
            .collect();
        if let Some(engine) = self.active_system()
            && let Err(message) = native_extensions::list(&engine.view, ids, self.proxy.clone())
        {
            self.notice = message;
        }
    }

    /// A private window: add the extensions the user added in a normal window
    /// (its profile starts empty each time). Folders that no longer hold a
    /// valid extension are skipped.
    fn add_private_extensions(&mut self) {
        let Some(engine) = self.active_system() else {
            return;
        };
        for saved in &self.settings.extensions {
            let folder = std::path::Path::new(&saved.folder);
            if native_extensions::check_folder(folder).is_ok() {
                let _ = native_extensions::add(&engine.view, folder, self.proxy.clone());
            }
        }
    }

    /// Unpack the built-in uBlock Origin (off the UI thread) when it is on.
    fn start_built_in_blocker(&mut self) {
        // Native fixtures opt in, so the others keep a profile with only the
        // extensions they add themselves.
        #[cfg(test)]
        if !TEST_BUILT_IN.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if !self.settings.built_in_blocker {
            return;
        }
        let (folder, proxy) = (self.built_in_folder.clone(), self.proxy.clone());
        let started = std::thread::Builder::new()
            .name("built-in-blocker".into())
            .spawn(move || {
                let unpacked = rust_browser::bundled::unpack(&folder);
                let _ = proxy.send_event(Event::BuiltInUnpacked(unpacked));
            });
        if started.is_err() {
            self.built_in_error = Some("Could not start preparing it.".into());
        }
    }

    /// The saved entry of the built-in uBlock Origin (normal windows).
    fn built_in_saved(&self) -> Option<&rust_browser::settings::SavedExtension> {
        self.settings.extensions.iter().find(|e| e.built_in)
    }

    /// The built-in uBlock Origin is unpacked: add it where it is missing.
    fn built_in_unpacked(&mut self, result: Result<PathBuf, String>) {
        match result {
            Ok(folder) => {
                self.built_in_error = None;
                self.built_in_path = Some(folder);
                self.check_built_in();
            }
            Err(error) => {
                self.notice = format!("The built-in ad blocker could not be prepared. {error}");
                self.built_in_error = Some(error);
            }
        }
    }

    /// Add the built-in uBlock Origin if it is on but not in this window's
    /// profile: a private window's in-memory profile always starts without it,
    /// and a normal profile lacks it on first start, after an update to a new
    /// release, or when WebView2's profile lost it.
    fn check_built_in(&mut self) {
        let Some(folder) = self.built_in_path.clone() else {
            return;
        };
        if !self.settings.built_in_blocker || self.built_in_adding {
            return;
        }
        let missing = if self.private {
            self.built_in_private.is_none()
        } else {
            match self.built_in_saved() {
                None => true,
                Some(saved) => {
                    saved.version != rust_browser::bundled::VERSION
                        || saved.folder != folder.display().to_string()
                        || (self.extensions_listed
                            && !self.extensions.iter().any(|e| e.id == saved.id))
                }
            }
        };
        if !missing {
            return;
        }
        let Some(engine) = self.active_system() else {
            return;
        };
        match native_extensions::add(&engine.view, &folder, self.proxy.clone()) {
            Ok(()) => self.built_in_adding = true,
            Err(message) => self.built_in_error = Some(message),
        }
    }

    /// Whether WebView2's answer to adding an extension is about the built-in
    /// uBlock Origin: it names that folder, or it is a failure while only the
    /// built-in one was being added.
    fn is_built_in_reply(
        &self,
        result: &Result<(native_extensions::Info, String), String>,
    ) -> bool {
        match result {
            Ok((_, folder)) => self
                .built_in_path
                .as_ref()
                .is_some_and(|path| *folder == path.display().to_string()),
            Err(_) => self.built_in_adding && self.pending_extension.is_none(),
        }
    }

    /// WebView2 answered adding the built-in uBlock Origin.
    fn built_in_added(&mut self, result: Result<(native_extensions::Info, String), String>) {
        self.built_in_adding = false;
        let (info, folder) = match result {
            Ok(added) => added,
            Err(message) => {
                self.notice = format!("The built-in ad blocker could not be turned on. {message}");
                self.built_in_error = Some(message);
                return;
            }
        };
        self.built_in_error = None;
        #[cfg(test)]
        {
            self.extension_added = Some(Ok(info.id.clone()));
        }
        if self.private {
            self.built_in_private = Some(info.id);
            return;
        }
        let first = self.built_in_saved().is_none();
        self.settings.extensions.retain(|e| !e.built_in);
        self.settings.extensions.insert(
            0,
            rust_browser::settings::SavedExtension {
                id: info.id,
                name: info.name.clone(),
                version: rust_browser::bundled::VERSION.into(),
                folder,
                blocks: Some(true),
                disabled: false,
                built_in: true,
            },
        );
        if first {
            self.inform(format!(
                "{}, the ad blocker that comes with Rust Browser, is on. Turn it off in Settings > Extensions.",
                info.name
            ));
        }
        self.persist();
        self.refresh_extensions();
        self.count_blocked_everywhere();
    }

    /// The built-in ad blocker as Settings and the shield show it.
    fn built_in_state(&self) -> ui::BuiltInBlocker {
        let saved = self.built_in_saved();
        let active = if self.private {
            self.built_in_private.is_some()
        } else {
            saved.is_some_and(|s| self.extensions.iter().any(|e| e.id == s.id && e.enabled))
        };
        let detail = if let Some(error) = &self.built_in_error {
            format!("Not running: {error}")
        } else if !self.settings.built_in_blocker {
            "Off.".into()
        } else if active {
            format!(
                "uBlock Origin {} blocks ads in normal and private windows.",
                rust_browser::bundled::VERSION
            )
        } else if saved.is_some() && self.extensions_listed {
            "Turned off in its row below.".into()
        } else {
            "Starting.".into()
        };
        ui::BuiltInBlocker {
            name: "uBlock Origin",
            enabled: self.settings.built_in_blocker,
            active,
            detail,
            can_update: false,
        }
    }

    /// Settings > Extensions: the built-in ad blocker's switch.
    fn set_built_in_blocker(&mut self, on: bool) -> Result<(), Box<dyn std::error::Error>> {
        if self.private {
            return Err("Change the built-in ad blocker in a normal window.".into());
        }
        if on {
            self.settings.built_in_blocker = true;
            self.built_in_error = None;
            self.persist();
            if self.built_in_path.is_some() {
                self.check_built_in();
            } else {
                self.start_built_in_blocker();
            }
            return Ok(());
        }
        match self.built_in_saved().map(|e| e.id.clone()) {
            // Removing it turns the switch off (see `extension_reply`).
            Some(id) => {
                let engine = self.active_system().ok_or(NO_SYSTEM_TAB)?;
                native_extensions::remove(&engine.view, id, self.proxy.clone())?;
            }
            None => {
                self.settings.built_in_blocker = false;
                self.persist();
            }
        }
        Ok(())
    }

    /// The rows shown in Privacy & security > Extensions.
    fn extension_rows(&self) -> Vec<ui::ExtensionRow> {
        self.settings
            .extensions
            .iter()
            .map(|saved| {
                let live = self.extensions.iter().find(|e| e.id == saved.id);
                ui::ExtensionRow {
                    id: saved.id.clone(),
                    name: live.map_or_else(|| saved.name.clone(), |e| e.name.clone()),
                    version: saved.version.clone(),
                    folder: saved.folder.clone(),
                    state: match live {
                        Some(e) if e.enabled => "on",
                        Some(_) => "off",
                        None if self.extensions_listed => "missing",
                        None => "off",
                    },
                    blocks: saved.blocks,
                    popup: self
                        .extension_popups
                        .get(&saved.id)
                        .is_some_and(Option::is_some),
                    built_in: saved.built_in,
                }
            })
            .collect()
    }

    /// Handle the result of an extension operation.
    fn extension_reply(&mut self, reply: native_extensions::Reply) {
        use native_extensions::Reply;
        match reply {
            Reply::Folder(Ok(None)) => {}
            Reply::Folder(Ok(Some(folder))) => {
                if self.private {
                    return;
                }
                match native_extensions::check_folder(&folder) {
                    Ok(version) => {
                        self.pending_extension = Some((folder.clone(), version.0, version.1));
                        if let Some(engine) = self.active_system()
                            && let Err(message) =
                                native_extensions::add(&engine.view, &folder, self.proxy.clone())
                        {
                            self.notice = message;
                        }
                    }
                    Err(message) => self.notice = message,
                }
            }
            Reply::Folder(Err(message)) => self.notice = message,
            Reply::Added(result) if self.is_built_in_reply(&result) => {
                self.built_in_added(result);
            }
            // A private window's copy of an extension added in a normal window.
            Reply::Added(Ok((info, _))) if self.private => {
                #[cfg(test)]
                {
                    self.extension_added = Some(Ok(info.id.clone()));
                }
                if !self.extensions.iter().any(|e| e.id == info.id) {
                    self.extensions.push(info);
                }
            }
            Reply::Added(Ok((info, folder))) => {
                #[cfg(test)]
                {
                    self.extension_added = Some(Ok(info.id.clone()));
                }
                let (version, blocks) = self
                    .pending_extension
                    .take()
                    .map_or((String::new(), None), |(_, version, blocks)| {
                        (version, Some(blocks))
                    });
                if !self.settings.extensions.iter().any(|e| e.id == info.id) {
                    self.settings
                        .extensions
                        .push(rust_browser::settings::SavedExtension {
                            id: info.id.clone(),
                            name: info.name.clone(),
                            version,
                            folder: folder
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(1024)
                                .collect(),
                            blocks,
                            disabled: false,
                            built_in: false,
                        });
                }
                self.inform(format!(
                    "Extension added: {}. It can read and change every website you open in normal windows.",
                    info.name
                ));
                self.persist();
                self.refresh_extensions();
                self.count_blocked_everywhere();
            }
            Reply::Added(Err(message)) => {
                #[cfg(test)]
                {
                    self.extension_added = Some(Err(message.clone()));
                }
                self.pending_extension = None;
                self.notice = message;
            }
            Reply::Listed(Ok(found)) => {
                // Keep a copy of each extension's on/off state for private windows.
                let mut changed = false;
                for saved in &mut self.settings.extensions {
                    if let Some(live) = found.iter().find(|e| e.id == saved.id)
                        && saved.disabled == live.enabled
                    {
                        saved.disabled = !live.enabled;
                        changed = true;
                    }
                }
                self.extensions = found;
                self.extensions_listed = true;
                if changed {
                    self.persist();
                }
                self.check_built_in();
            }
            Reply::Listed(Err(message)) => self.notice = message,
            Reply::Changed(id, Ok(enabled)) => {
                let name = self
                    .settings
                    .extensions
                    .iter()
                    .find(|e| e.id == id)
                    .map_or("The extension", |e| e.name.as_str());
                let text = format!(
                    "{name} is now {}. This lasts after a restart.",
                    if enabled { "on" } else { "off" }
                );
                self.inform(text);
                self.refresh_extensions();
            }
            Reply::Changed(_, Err(message)) => self.notice = message,
            Reply::Removed(id, Ok(())) => {
                let built_in = self.built_in_saved().is_some_and(|e| e.id == id);
                self.settings.extensions.retain(|e| e.id != id);
                self.extensions.retain(|e| e.id != id);
                if built_in {
                    // Not added again until the switch is turned back on.
                    self.settings.built_in_blocker = false;
                    self.inform(
                        "The built-in ad blocker is off. Turn it back on in Settings > Extensions."
                            .into(),
                    );
                } else {
                    self.inform("Extension removed.".into());
                }
                if !self.counts_blocked() {
                    // Nothing left to count for: stop the engine's network events.
                    self.stop_counting_everywhere();
                }
                self.persist();
            }
            Reply::Removed(_, Err(message)) => self.notice = message,
            #[cfg(test)]
            Reply::Installed(found) => self.extension_probe = Some(found),
        }
    }

    /// WebView2's form autofill (contact details) for new content views.
    /// Private windows never have it; logins are Rust Browser's own.
    fn autofill(&self) -> bool {
        !self.private && self.settings.autofill
    }

    /// Apply the switches to every open content view of every window, so a
    /// change takes effect without a restart. Views created later get them from
    /// `forms()`.
    fn apply_forms_everywhere(&self) -> Result<(), Box<dyn std::error::Error>> {
        let autofill = self.autofill();
        let mut failed = false;
        for window in &self.windows {
            for engine in window
                .tabs
                .items
                .iter()
                .filter_map(|t| t.content.engine.system())
            {
                failed |= native_security::apply_forms(&engine.view, autofill).is_err();
            }
        }
        if failed {
            return Err("The setting could not be applied to every open tab. Restart Rust Browser to apply it everywhere.".into());
        }
        Ok(())
    }

    /// The most recently focused window, which receives links from other apps.
    fn focused_index(&self) -> usize {
        self.focus_order
            .first()
            .and_then(|id| self.windows.iter().position(|w| w.window.id() == *id))
            .unwrap_or(self.current.min(self.windows.len() - 1))
    }
    fn select_focused(&mut self) {
        self.current = self.focused_index();
    }
    /// Whether the window being handled is the one with focus. A single window
    /// counts as focused before Windows reports it.
    fn is_focused(&self) -> bool {
        self.windows.len() == 1 || self.focused_index() == self.current
    }
    /// Record that window `id` has focus.
    fn focused(&mut self, id: WindowId) {
        self.focus_order.retain(|w| *w != id);
        self.focus_order.insert(0, id);
    }

    /// Open a normal window with `restore`'s tabs, or the new-tab page. With
    /// `foreground` it takes focus; otherwise (startup restore) it opens behind
    /// the focused window and last in the focus order.
    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        restore: Option<storage::WindowSnapshot>,
        foreground: bool,
    ) -> Result<(), String> {
        if self.private {
            return Err("New windows open from a normal window. Use Ctrl+Shift+N for another private window.".into());
        }
        if self.windows.len() >= storage::MAX_WINDOWS {
            return Err(format!(
                "At most {} windows can be open. Close a window to open another.",
                storage::MAX_WINDOWS
            ));
        }
        let failed = |_| "A new window could not be created.".to_string();
        let window = new_native_window(event_loop, foreground).map_err(failed)?;
        let source = next_toolbar_source();
        let toolbar = build_toolbar(
            &window,
            &mut self.toolbar_context,
            &self.proxy,
            self.private,
            source,
            foreground,
            ViewRole::Toolbar,
        )
        .map_err(|_| "A new window's toolbar could not be created.".to_string())?;
        self.windows.push(WindowState {
            tabs: Tabs::with_ids(self.tab_ids.clone()),
            retired: Vec::new(),
            closed: ClosedTabs::default(),
            toolbar,
            toolbar_source: source,
            toolbar_alert_shown: false,
            toolbar_probe: None,
            toolbar_checks: 0,
            #[cfg(test)]
            toolbar_alerts: 0,
            retired_toolbar: None,
            shown_page: None,
            outgoing: None,
            toolbar_restarts: Vec::new(),
            side_restarts: [Vec::new(), Vec::new()],
            window,
            notice: String::new(),
            info_notice: String::new(),
            panel: None,
            fullscreen: None,
            fullscreen_notice: None,
            focus_pending: false,
            menu_open: false,
            menu_area: None,
            find_shown: Cell::new(None),
            find_area: Cell::new(None),
            menu_opened_at: None,
            page_menu: None,
            not_printed: None,
            extension_popup: None,
            popup_blurred: None,
            retired_popups: Vec::new(),
            last_popup: 0,
            tabs_view: None,
            library_view: None,
            library_panel: None,
            library_width: LIBRARY_WIDTH,
            chrome_height: ui::HEIGHT,
            last_render: RefCell::new(String::new()),
            last_title: RefCell::new(String::new()),
            told_titles: RefCell::default(),
            native_theme: Cell::new(None),
        });
        self.current = self.windows.len() - 1;
        if !foreground {
            // Not focused yet: keep page focus requests out of this window.
            let first = self.windows[0].window.id();
            if !self.focus_order.contains(&first) {
                self.focus_order.insert(0, first);
            }
        }
        let restore = restore.unwrap_or_else(|| storage::WindowSnapshot {
            tabs: vec![navigation::HOME.into()],
            ..Default::default()
        });
        // A website that cannot open again is left out.
        let _ = self.restore_tabs(&restore);
        if self.tabs.items.is_empty() {
            let _ = self.open_tab(navigation::HOME.into());
        }
        if self.activate().is_err() {
            self.notice = "This window's tabs could not all be shown.".into();
        }
        if self.sync_vertical_tabs().is_err() {
            self.notice = "The tab column could not be shown; tabs stay at the top.".into();
        }
        let id = self.window.id();
        if foreground {
            self.focused(id);
            self.window.focus_window();
        } else {
            self.focus_order.push(id);
        }
        self.persist();
        Ok(())
    }

    /// Hide window `index` and its views now and destroy them after the retirement
    /// delay. Its tabs are kept in memory for "Reopen closed window" when
    /// `remember` is set. The caller must not close the last window this way.
    fn retire_window(&mut self, index: usize, remember: bool) {
        let window = self.windows.remove(index);
        let id = window.window.id();
        if remember {
            // It opens on its first tab, and its pages give their own titles.
            let tabs = storage::WindowSnapshot {
                active: 0,
                titles: Vec::new(),
                keep_awake: Vec::new(),
                ..Self::window_snapshot(&window)
            };
            self.closed_windows.insert(0, tabs);
            self.closed_windows.truncate(storage::MAX_WINDOWS);
        }
        {
            let mut permissions = self.permissions.borrow_mut();
            let mut popups = self.popups.borrow_mut();
            for tab in &window.tabs.items {
                permissions.cancel_tab(tab.id);
                popups.cancel_tab(tab.id);
                let _ = tab.content.engine.set_visible(false);
                if let Some(own) = tab.content.engine.own() {
                    own.close();
                }
            }
        }
        let _ = window.toolbar.set_visible(false);
        window.window.set_visible(false);
        self.focus_order.retain(|w| *w != id);
        self.closing_windows
            .push((Instant::now() + RETIRE_DELAY, window));
        self.current = self.focused_index();
    }

    /// Close the window being handled while others stay open.
    fn close_window(&mut self) {
        self.close_extension_popup(false);
        let tabs = self
            .tabs
            .items
            .iter()
            .filter(|t| t.url != navigation::HOME)
            .count();
        self.retire_window(self.current, true);
        if tabs > 0 {
            self.inform(format!(
                "A window with {tabs} tab{} was closed. Menu (⋮) > Reopen closed window brings it back until Rust Browser exits.",
                if tabs == 1 { "" } else { "s" }
            ));
        }
        let _ = self.activate();
        self.persist();
        self.render_all();
        self.window.focus_window();
    }

    /// Reopen the most recently closed window of this session.
    fn reopen_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let Some(restore) = self.closed_windows.first().cloned() else {
            return Err("No window was closed in this session.".into());
        };
        self.open_window(event_loop, Some(restore), true)?;
        self.closed_windows.remove(0);
        Ok(())
    }

    /// Render every window's toolbar (each renders only what changed).
    fn render_all(&mut self) {
        let current = self.current;
        for index in 0..self.windows.len() {
            self.current = index;
            self.render();
        }
        self.current = current;
    }

    /// Choose the window an application event belongs to before it is handled.
    /// Events for a tab or toolbar that no longer exists keep the current window.
    fn route(&mut self, event: Event) -> Event {
        match &event {
            Event::WindowCommand(id, _) => {
                self.select_window(*id);
            }
            // Keyboard accelerators act on the window that has focus.
            Event::Command(_) => self.select_focused(),
            Event::Page(tab, _)
            | Event::PageFocused(tab)
            | Event::NavigationBlocked(tab)
            | Event::PageClose(tab)
            | Event::Fullscreen(tab, _)
            | Event::EngineProcess(tab, _)
            | Event::ZoomChanged(tab)
            | Event::FindResult(tab, _)
            | Event::OwnPage(tab)
            | Event::OpenInOwnEngine(tab, _)
            | Event::Forms(tab, _)
            | Event::Blocked(tab)
            | Event::DownloadRequested(_, tab)
            | Event::SuspensionResult { id: tab, .. } => {
                self.select_tab(*tab);
            }
            Event::ToolbarProcess(source, _) | Event::ToolbarResponsive(source, _) => {
                self.select_toolbar(*source);
            }
            Event::ExtensionPopupTarget(ticket, _) | Event::ExtensionPopup(ticket, _) => {
                if let Some(index) = self.windows.iter().position(|w| w.last_popup == *ticket) {
                    self.current = index;
                }
            }
            Event::PermissionPrompt => {
                let tab = self.permissions.borrow().prompt().map(|p| p.tab);
                if let Some(tab) = tab {
                    self.select_tab(tab);
                }
            }
            Event::PopupRequested(ticket) => {
                let source = self.popups.borrow().source(*ticket);
                if let Some(source) = source {
                    self.select_tab(source);
                }
            }
            _ => {}
        }
        match event {
            Event::WindowCommand(_, command) => Event::Command(command),
            other => other,
        }
    }
}

impl WindowState {
    /// Whether the page shown is an own-engine tab's that has no picture yet.
    fn awaits_picture(&self) -> bool {
        self.tabs
            .items
            .iter()
            .find(|tab| self.shown_page == Some(tab.id))
            .and_then(|tab| tab.content.engine.own())
            .is_some_and(crate::own_tab::OwnTab::awaits_picture)
    }

    /// The selected own-engine tab whose warning is the notice shown, with that
    /// warning: it shows only while the window has no notice of its own.
    fn own_warning(&self) -> Option<(&crate::own_tab::OwnTab, crate::own_warning::Warning)> {
        if !self.notice.is_empty() {
            return None;
        }
        let own = self.tabs.active()?.content.engine.own()?;
        Some((own, own.warning()?))
    }

    /// Show `text` as information (a completed action, progress), not as a problem.
    fn inform(&mut self, text: String) {
        self.info_notice.clone_from(&text);
        self.notice = text;
    }
}

impl std::ops::Deref for Session {
    type Target = WindowState;
    fn deref(&self) -> &WindowState {
        &self.windows[self.current]
    }
}
impl std::ops::DerefMut for Session {
    fn deref_mut(&mut self) -> &mut WindowState {
        &mut self.windows[self.current]
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.permissions.borrow_mut().cancel_all();
        self.popups.borrow_mut().clear();
        self.downloads.borrow_mut().shutdown();
    }
}

/// Start profile `id` in a process of its own (or hand over to the one already
/// running it, which then opens a new window). `private` opens a private window
/// of that profile.
pub fn open_profile(id: &str, private: bool) -> std::io::Result<()> {
    open_profile_at(id, private, None)
}

/// Open profile `id` (private or not), showing `link` instead of its usual tabs.
/// `link` must already be a validated bookmark address.
pub fn open_profile_at(id: &str, private: bool, link: Option<&str>) -> std::io::Result<()> {
    if !rust_browser::profiles::valid_id(id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Unknown profile.",
        ));
    }
    #[cfg(test)]
    {
        OPENED_PROFILES.with(|opened| opened.borrow_mut().push((id.to_string(), private)));
        OPENED_LINKS.with(|opened| opened.borrow_mut().extend(link.map(str::to_string)));
        Ok(())
    }
    #[cfg(not(test))]
    {
        std::process::Command::new(std::env::current_exe()?)
            .args(rust_browser::launch::profile_args(id, private, link))
            .spawn()
            .map(|_| ())
    }
}

#[cfg(test)]
thread_local! {
    /// Profiles fixtures asked to open (tests never start processes).
    pub static OPENED_PROFILES: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
    /// Links those profiles were asked to show.
    pub static OPENED_LINKS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

impl Session {
    /// Read the list of profiles again (another profile may have changed it).
    fn refresh_profiles(&mut self) {
        if let Ok(registry) = rust_browser::profiles::load(&self.profiles_root) {
            self.profiles = registry;
        }
        self.profiles_open = self
            .profiles
            .profiles
            .iter()
            .filter(|p| p.id != self.profile_id)
            .filter(|p| rust_browser::profiles::is_open(&self.profiles_root, &p.id))
            .map(|p| p.id.clone())
            .collect();
    }

    /// Every profile for the toolbar, this window's first.
    fn profile_rows(&self) -> Vec<ui::ProfileRow<'_>> {
        let mut rows: Vec<_> = self
            .profiles
            .profiles
            .iter()
            .map(|p| ui::ProfileRow {
                id: &p.id,
                name: &p.name,
                color: &p.color,
                current: p.id == self.profile_id,
                open: self.profiles_open.contains(&p.id),
            })
            .collect();
        rows.sort_by_key(|row| !row.current);
        rows
    }

    /// This profile's name, when there is more than one profile to tell apart.
    fn profile_name(&self) -> Option<&str> {
        (self.profiles.profiles.len() > 1)
            .then(|| self.profiles.get(&self.profile_id))
            .flatten()
            .map(|p| p.name.as_str())
    }

    /// Run a change to the list of profiles and keep the result.
    fn change_profiles<T>(
        &mut self,
        change: impl FnOnce(&mut rust_browser::profiles::Registry) -> std::io::Result<T>,
    ) -> Result<T, Box<dyn std::error::Error>> {
        if self.private {
            return Err("Manage profiles from a normal window.".into());
        }
        let result = rust_browser::profiles::update(&self.profiles_root, change);
        self.refresh_profiles();
        Ok(result?)
    }

    /// The first window of a process, from the parsed command line.
    fn create(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        start: Start,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let private = start.private;
        let mut session = Self::create_full(
            event_loop,
            proxy,
            start.profile,
            start.private,
            start.links,
            start.lock,
        )?;
        session.profile_id = start.profile_id;
        session.profiles_root = start.profiles_root;
        session.refresh_profiles();
        if !private {
            let root = session.profiles_root.clone();
            let id = session.profile_id.clone();
            let _ = std::thread::Builder::new()
                .name("profiles".into())
                .spawn(move || {
                    let _ = rust_browser::profiles::mark_used(&root, &id);
                    rust_browser::profiles::sweep_deleted(&root);
                });
        }
        if !private {
            session.start_handoff();
            session.clear_toolbar_autofill_once();
            session.explain_own_logins_once();
            session.refresh_extensions();
        }
        session.start_built_in_blocker();
        if private {
            session.add_private_extensions();
        }
        if session.sync_vertical_tabs().is_err() {
            session.notice = "The tab column could not be shown; tabs stay at the top.".into();
        }
        // Reopen the other windows of the restored session, then give focus back to
        // the window that was focused last.
        let first = session.windows[0].window.id();
        for restore in std::mem::take(&mut session.pending_restore) {
            if let Err(message) = session.open_window(event_loop, Some(restore), false) {
                session.select_window(first);
                session.notice = message;
                break;
            }
        }
        session.select_window(first);
        // The saved main window receives links and stays first in the next save;
        // restored windows opened behind it.
        session.focused(first);
        session.window.focus_window();
        session.persist();
        Ok(session)
    }

    /// Listen for later launches of this profile. If anything else already owns
    /// the endpoint, keep browsing and say that links cannot be handed over.
    fn start_handoff(&mut self) {
        use crate::native_handoff::{Server, ServerError, UI_TIMEOUT};
        use rust_browser::handoff::Status;
        let Some(name) = crate::native_handoff::endpoint(&self.profile) else {
            return;
        };
        let proxy = self.proxy.clone();
        let dispatch: crate::native_handoff::Dispatch = std::sync::Arc::new(move |request| {
            let (reply, answer) = std::sync::mpsc::sync_channel(1);
            if proxy.send_event(Event::HandOff(request, reply)).is_err() {
                return Status::Closing;
            }
            answer
                .recv_timeout(UI_TIMEOUT)
                .unwrap_or(Status::NotResponding)
        });
        match Server::start(&name, dispatch) {
            Ok(server) => self.handoff = Some(server),
            Err(ServerError::Taken) => {
                self.notice = "Links from other apps cannot reach this window: another program already uses its link channel. Close other copies of Rust Browser, then restart it.".into();
            }
            Err(ServerError::Failed) => {}
        }
    }

    /// Open Windows Default apps, at this browser's page when Setup registered it.
    /// Windows 11 requires the user to choose the default; nothing is changed here.
    fn open_default_apps(&mut self) {
        let name = storage::installation_value("RegisteredName").filter(|name| {
            !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
        });
        let uri = match &name {
            Some(name) => format!(
                "ms-settings:defaultapps?registeredAppUser={}",
                escape_component(name)
            ),
            None => "ms-settings:defaultapps".to_string(),
        };
        self.notice = if !launch_settings(&uri) {
            "Windows Settings could not be opened. Open Settings, then Apps, then Default apps."
                .into()
        } else if name.is_some() {
            "Windows Settings opened at Default apps. Windows asks you to choose: select Rust Browser there and set it for HTTP and HTTPS. Rust Browser cannot change this for you.".into()
        } else {
            "Windows Settings opened at Default apps. This copy was not installed with Setup, so Windows does not list it as a browser. Install Rust Browser with Setup to choose it as your default.".into()
        };
    }

    /// Open what a later launch handed over, then bring this window forward.
    fn hand_off(
        &mut self,
        event_loop: &ActiveEventLoop,
        request: rust_browser::handoff::Request,
    ) -> rust_browser::handoff::Status {
        use rust_browser::handoff::{Request, Status};
        if !self.ready || self.clearing.is_some() {
            return Status::Busy;
        }
        // Links from other apps go to the most recently focused window.
        self.select_focused();
        let opened = match request {
            Request::Open(links) => {
                let mut opened = 0;
                for link in links {
                    // Checked again with the command-line policy.
                    match navigation::external(&link)
                        .map_err(|e| e.to_string())
                        .and_then(|url| self.open_tab(url).map_err(|e| e.to_string()))
                    {
                        Ok(()) => opened += 1,
                        Err(error) => self.notice = error,
                    }
                }
                opened
            }
            Request::NewWindow => match self.open_window(event_loop, None, true) {
                Ok(()) => {
                    // open_window focused and saved the new window.
                    self.window.set_minimized(false);
                    return Status::Accepted;
                }
                Err(message) => {
                    self.notice = message;
                    self.render();
                    return Status::Refused;
                }
            },
        };
        if opened == 0 {
            return Status::Refused;
        }
        if self.activate().is_err() {
            return Status::Refused;
        }
        self.persist();
        self.render();
        // The launching process allowed this one to take the foreground.
        self.window.set_minimized(false);
        self.window.focus_window();
        Status::Accepted
    }
    /// Fixtures: a session on an explicit profile without a pre-taken lock.
    #[cfg(test)]
    fn create_at(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        normal_profile: PathBuf,
        private: bool,
        launch: impl IntoIterator<Item = String>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Self::create_full(event_loop, proxy, normal_profile, private, launch, None)
    }
    fn create_full(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        normal_profile: PathBuf,
        private: bool,
        launch: impl IntoIterator<Item = String>,
        lock: Option<std::fs::File>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        // The built-in uBlock Origin is unpacked once into the normal profile, and
        // private windows of the profile run that same copy.
        let built_in_folder = normal_profile.join("built-in");
        // Sweep only dead, recognized leases; live private windows retain their locks.
        let sweep_profile = normal_profile.clone();
        let normal_session = normal_profile.join("session.json");
        let _ = std::thread::Builder::new()
            .name("private-recovery".into())
            .spawn(move || {
                let _ = PrivateLease::sweep(&sweep_profile);
            });
        let private_lease = if private {
            Some(PrivateLease::create(&normal_profile)?)
        } else {
            None
        };
        let profile = private_lease
            .as_ref()
            .map(|lease| lease.path.clone())
            .unwrap_or(normal_profile);
        let error_proxy = proxy.clone();
        let (store, snapshot, recovered) = if private {
            // Private windows read a few settings from the normal profile,
            // read-only: whether tabs go down the side, whether the built-in ad
            // blocker is on, and which extensions to run. Nothing else is read, and
            // private windows never write settings.
            let mut snapshot = Snapshot::default();
            (
                snapshot.settings.vertical_tabs,
                snapshot.settings.built_in_blocker,
                snapshot.settings.extensions,
            ) = normal_private_settings(&normal_session);
            (None, snapshot, false)
        } else {
            let on_error = move || {
                let _ = error_proxy.send_event(Event::StorageError);
            };
            let (store, snapshot, recovered) = match lock {
                Some(lock) => Store::open_locked(&profile, lock, on_error)?,
                None => Store::open(&profile, on_error)?,
            };
            (Some(store), snapshot, recovered)
        };
        // Own-engine tabs come back only while the switch is on; otherwise they
        // are left out of this start (and so of the next save).
        let mut snapshot = snapshot;
        if !test_pages::AVAILABLE || !snapshot.settings.own_engine || private {
            snapshot.drop_own_tabs();
        }
        let diagnostic_proxy = proxy.clone();
        let diagnostics =
            diagnostics::Recorder::start((!private).then_some(profile.as_path()), move |report| {
                let _ = diagnostic_proxy.send_event(Event::DiagnosticsUpdated(report));
            })
            .unwrap_or_else(|_| diagnostics::Recorder::disabled());
        let library = Worker::start(
            if private {
                PathBuf::from(":memory:")
            } else {
                profile.join("library.sqlite")
            },
            {
                let proxy = proxy.clone();
                move |reply| {
                    let _ = proxy.send_event(Event::Library(reply));
                }
            },
        )?;
        let main = snapshot.main_window();
        let window = new_native_window(event_loop, true)?;
        let content_context = WebContext::new(Some(profile.join("content")));
        let mut toolbar_context = WebContext::new(Some(profile.join("toolbar")));
        let toolbar_source = next_toolbar_source();
        let toolbar = build_toolbar(
            &window,
            &mut toolbar_context,
            &proxy,
            private,
            toolbar_source,
            true,
            ViewRole::Toolbar,
        )?;
        let tab_ids = Rc::new(std::cell::Cell::new(1));
        let first_window = WindowState {
            tabs: Tabs::with_ids(tab_ids.clone()),
            retired: Vec::new(),
            closed: ClosedTabs::default(),
            toolbar,
            toolbar_source,
            toolbar_alert_shown: false,
            toolbar_probe: None,
            toolbar_checks: 0,
            #[cfg(test)]
            toolbar_alerts: 0,
            retired_toolbar: None,
            shown_page: None,
            outgoing: None,
            toolbar_restarts: Vec::new(),
            side_restarts: [Vec::new(), Vec::new()],
            window,
            notice: if recovered {
                "Session recovery performed. Invalid originals were preserved; the last valid snapshot was used when available.".into()
            } else {
                String::new()
            },
            info_notice: String::new(),
            panel: None,
            fullscreen: None,
            fullscreen_notice: None,
            focus_pending: false,
            menu_open: false,
            menu_area: None,
            find_shown: Cell::new(None),
            find_area: Cell::new(None),
            menu_opened_at: None,
            page_menu: None,
            not_printed: None,
            extension_popup: None,
            popup_blurred: None,
            retired_popups: Vec::new(),
            last_popup: 0,
            tabs_view: None,
            library_view: None,
            library_panel: None,
            library_width: LIBRARY_WIDTH,
            chrome_height: ui::HEIGHT,
            last_render: RefCell::new(String::new()),
            last_title: RefCell::new(String::new()),
            told_titles: RefCell::default(),
            native_theme: Cell::new(None),
        };
        let mut session = Self {
            windows: vec![first_window],
            current: 0,
            tab_ids,
            focus_order: Vec::new(),
            closing_windows: Vec::new(),
            closed_windows: Vec::new(),
            pending_restore: Vec::new(),
            content_context,
            toolbar_context,
            proxy,
            settings: snapshot.settings,
            library_data: Data::default(),
            filter: Filter::default(),
            menu_folder: None,
            revision: 0,
            run_id: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_string(),
            downloads: Rc::new(RefCell::new(native_downloads::Manager::default())),
            library,
            diagnostics,
            diagnostic_warning_shown: false,
            store,
            profiles_root: profile.clone(),
            profile,
            profile_id: rust_browser::profiles::DEFAULT_ID.into(),
            profiles: rust_browser::profiles::Registry::default(),
            profiles_open: Vec::new(),
            private,
            permissions: Rc::new(RefCell::new(native_security::Permissions::default())),
            popups: Rc::new(RefCell::new(native_popup::Manager::default())),
            engine_lost: false,
            own_engine: None,
            own_engine_offered: Rc::default(),
            own_looks: OwnLooks::default(),
            engine_restarts: Vec::new(),
            handoff: None,
            unrecorded_failures: Vec::new(),
            ready: false,
            clearing: None,
            next_clear: 0,
            permission_lockout: false,
            started: Instant::now(),
            next_background: Instant::now(),
            last_background: Instant::now(),
            last_snapshot: RefCell::new(None),
            titles_saved: Turns::new(&TITLES_SAVED),
            #[cfg(test)]
            told_and_saved: Cell::default(),
            unsaved_windows: Vec::new(),
            pending_extension: None,
            extensions: Vec::new(),
            extensions_listed: false,
            built_in_folder,
            built_in_path: None,
            built_in_adding: false,
            built_in_private: None,
            built_in_error: None,
            extension_popups: std::collections::HashMap::new(),
            popup_tickets: 0,
            logins: None,
            logins_failed: None,
            offer: None,
            offers: 0,
            password_import: None,
            #[cfg(test)]
            picked_passwords: None,
            #[cfg(test)]
            extension_probe: None,
            #[cfg(test)]
            extension_added: None,
            #[cfg(test)]
            toolbar_autofill_clears: Vec::new(),
            _private_lease: private_lease,
        };
        let restored = if session.settings.restore_session {
            main
        } else {
            storage::WindowSnapshot {
                tabs: vec![navigation::HOME.into()],
                ..Default::default()
            }
        };
        session.restore_tabs(&restored)?;
        // WebView2 is prepared through a website view: a session restored with
        // only own-engine tabs gets a new-tab page as well.
        if session
            .tabs
            .items
            .iter()
            .all(|tab| tab.content.engine.system().is_none())
        {
            let selected = session.tabs.active().map(|tab| tab.id);
            session.open_tab(navigation::HOME.into())?;
            if let Some(id) = selected {
                session.tabs.select(id);
            }
        }
        if session.settings.restore_session {
            session.pending_restore = snapshot.other_windows;
        }
        // Links from the command line open additional tabs rather than discarding
        // restoration. They were validated by the parser and are checked again here.
        for input in launch {
            match navigation::external(&input) {
                Ok(url) => {
                    if let Err(error) = session.open_tab(url) {
                        session.notice = error.to_string();
                    }
                }
                Err(error) => session.notice = error,
            }
        }
        session.activate()?;
        // With other windows still to reopen, saving now would drop them.
        if session.pending_restore.is_empty() {
            session.persist();
        }
        if session.library_action(Action::Refresh).is_err() {
            session.notice="Library database is unavailable. Browsing remains available; check profile access or use the browser version that created this library.".into();
        }
        session.reset_engine_permissions()?;
        Ok(session)
    }

    /// Reset WebView2's legacy remembered permission states before any website
    /// loads. All new decisions are scoped in our library with SavesInProfile=false.
    fn reset_engine_permissions(&self) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(engine) = self.active_system() {
            native_security::clear(
                &engine.view,
                &ClearRequest {
                    permissions: true,
                    confirmed: true,
                    ..ClearRequest::default()
                },
                true,
                0,
                self.proxy.clone(),
            )?;
        }
        Ok(())
    }

    /// Whether this window offers own-engine tabs: a build with the own engine,
    /// its switch on, and a normal window.
    fn own_engine_on(&self) -> bool {
        test_pages::AVAILABLE && self.settings.own_engine && !self.private
    }

    /// Open `place` in a new own-engine tab of the window being handled.
    fn open_own_tab(&mut self, place: Place) -> Result<(), Box<dyn std::error::Error>> {
        if !self.own_engine_on() {
            return Err(if self.private {
                "Own engine tabs open only in normal windows."
            } else {
                "Turn on Own engine (experimental) in Settings > System first."
            }
            .into());
        }
        if self.tabs.items.len() >= MAX_TABS {
            return Err("The 64-tab limit has been reached.".into());
        }
        if self.own_engine.is_none() {
            self.own_engine = Some(OwnEngine::new(self.network_wake())?);
        }
        let Some(own_engine) = &self.own_engine else {
            return Err("The own engine could not start.".into());
        };
        let id = self.tabs.next_id();
        let proxy = std::sync::Mutex::new(self.proxy.clone());
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(move || {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(Event::OwnPage(id));
            }
        });
        let (keys, focus) = (self.proxy.clone(), self.proxy.clone());
        let listener = Listener {
            // The same shortcuts as in a website's view, Escape included.
            shortcut: Box::new(move |key, held, repeats| {
                // Only here: in a website's view the system engine has its own F3.
                let finds = key == VK_F3 && !held.control && !held.alt;
                let command = if finds {
                    Some(Command::FindNext(!held.shift))
                } else {
                    ui::shortcut(key, held.control, held.alt, held.shift)
                };
                let Some(command) = command else {
                    return false;
                };
                if finds || !repeats || ui::repeatable(&command) {
                    let _ = keys.send_event(Event::Command(command));
                }
                true
            }),
            focused: Box::new(move || {
                let _ = focus.send_event(Event::PageFocused(id));
            }),
            wake,
        };
        let window = &self.windows[self.current].window;
        let tab = own_engine.open(place, window, listener)?;
        tab.set_scale(window.scale_factor());
        tab.area()
            .set_surface(native_window::surface(self.settings.theme));
        let url = tab.address();
        let page = Page {
            engine: TabEngine::Own(tab),
            state: State::default(),
            lifecycle: Lifecycle::default(),
            opener: None,
            leaving_for_home: false,
            stands_for: None,
            forms: Forms::default(),
        };
        self.tabs.push(url, page)?;
        if let Some(tab) = self.tabs.active_mut() {
            follow_own_page(tab);
        }
        Ok(())
    }

    /// What wakes the browser for [`Session::own_network`].
    fn network_wake(&self) -> std::sync::Arc<dyn Fn() + Send + Sync> {
        let proxy = std::sync::Mutex::new(self.proxy.clone());
        std::sync::Arc::new(move || {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(Event::OwnNetwork);
            }
        })
    }

    /// The network process sent something: hands it to the tabs that asked, which are
    /// then looked at themselves, if it is its turn. Otherwise this is asked again in a
    /// moment.
    fn own_network_sent(&mut self) {
        let Some(own_engine) = &self.own_engine else {
            return;
        };
        if self.own_looks.may_look(Sender::Network) {
            own_engine.fetching().pump();
        } else {
            own_engine.fetching().wake_later();
        }
    }

    /// An own-engine tab's page process sent something: looks at the tab if it is its turn.
    /// Otherwise the tab's own clock asks again in a moment. False if the look was put off.
    fn own_page_sent(&mut self, id: TabId) -> bool {
        let looks = self.own_looks.may_look(Sender::Tab(id));
        if looks {
            self.own_page(id);
        } else if let Some(own) = self.tabs.get_mut(id).and_then(|t| t.content.engine.own()) {
            own.wake_later();
        }
        looks
    }

    /// Nothing else waits: looks at the own-engine tabs, and the network process, that were
    /// put off.
    fn look_at_own_pages(&mut self) {
        let current = self.current;
        for sender in self.own_looks.nothing_else_waits() {
            match sender {
                Sender::Tab(id) => {
                    if self.select_tab(id) {
                        self.own_page(id);
                    }
                }
                Sender::Network => {
                    if let Some(own_engine) = &self.own_engine {
                        own_engine.fetching().pump();
                    }
                }
            }
        }
        self.current = current.min(self.windows.len() - 1);
    }

    /// An own-engine tab's page process sent something: show its picture,
    /// title, warning or why it stopped. A stop writes only its code to the
    /// diagnostics record.
    fn own_page(&mut self, id: TabId) {
        use crate::own_tab::{self, Cause};
        use page_bridge::host::{Change, NotCopied};
        let panel = self.effective_panel();
        let current = self.current;
        let is_focused = self.is_focused();
        let window = &mut self.windows[current];
        let is_selected = window.tabs.active().is_some_and(|tab| tab.id == id);
        let Some(tab) = window.tabs.get_mut(id) else {
            return;
        };
        let Some(own) = tab.content.engine.own() else {
            return;
        };
        let had_keyboard = own.area().is_focused();
        let mut links = Vec::new();
        let mut beside = Vec::new();
        let mut menu = None;
        let mut copied = None;
        let mut marked_line = None;
        let mut causes = Vec::new();
        let warning = own.warning();
        let changes = own.pump();
        let moved = own.take_moved();
        let visit = own.take_visit();
        // Counted without the address.
        for refusal in own.take_refusals() {
            self.diagnostics.record(refusal.code());
        }
        // The page process's clock wakes this once a second with nothing new,
        // and scrolling changes only what the page area shows.
        let state = &tab.content.state;
        let settled = !state.loading && !state.failed && state.message.is_empty();
        let same_warning = own.warning() == warning;
        let only_page = |change: &Change| match change {
            Change::Picture | Change::Complete => settled,
            Change::Scrolled(_) | Change::ScrolledBefore { .. } | Change::Ready => true,
            _ => false,
        };
        // The rules for real sites can find something missing that the page never hears of.
        if !moved && visit.is_none() && same_warning && changes.iter().all(only_page) {
            return;
        }
        // Decides where its links may lead: those of the page shown, which only has any while
        // the tab goes by it (`OwnTab::pump`).
        let place = own.place_shown();
        for change in changes {
            match change {
                // It can show long before all of it is there.
                Change::Picture | Change::Complete if own.stopped().is_none() => {
                    tab.content.state.loading = own.loading();
                    tab.content.state.failed = false;
                    if !own.loading() {
                        tab.content.state.message.clear();
                    }
                }
                Change::Picture
                | Change::Complete
                | Change::Scrolled(_)
                | Change::ScrolledBefore { .. } => {}
                // Its tab gives it its files.
                Change::Ready | Change::Wanted(_) => {}
                // The tab returned to that page (`moved`), or can no more.
                Change::NoText | Change::BeforeGone => {}
                Change::Title(title) => {
                    tab.title = shown_title(&title, 120);
                }
                Change::LinkFollowed { address, opens } => {
                    if opens == Opens::Here {
                        links.push(place.linked(&address));
                    // The person has gone on to another tab, which nothing may push aside.
                    } else if is_selected {
                        match place.linked(&address) {
                            Ok(place) => beside.push((place, opens)),
                            Err(refused) => links.push(Err(refused)),
                        }
                    }
                }
                Change::MenuAt(about) => {
                    let link = about.link.as_deref();
                    let about = PageMenu::new(place.clone(), link, about.marked);
                    menu = Some((about, own.menu_at()));
                }
                // Only from the tab being looked at.
                Change::Copied(text) if is_selected && is_focused => copied = Some(Ok(text)),
                Change::NotCopied(why) if is_selected => copied = Some(Err(why)),
                Change::Copied(_) | Change::NotCopied(_) => {}
                Change::MarkedLine(line) if is_selected => marked_line = Some(line),
                // The find bar tells what was found, as long as it is open.
                Change::MarkedLine(_) | Change::Found(_) => {}
                // The tab warns of it as long as it shows the page.
                Change::Notice(_) | Change::StyleSheetMissing { .. } | Change::Forwards(_) => {}
                // The page area dims itself; the toolbar asks whether to wait.
                Change::Hung | Change::Responding => {}
                Change::Stopped(stop) => {
                    let Some(cause) = Cause::of(&stop) else {
                        continue;
                    };
                    tab.content.state.loading = false;
                    tab.content.state.failed = true;
                    tab.content.state.message = cause.sentence().into();
                    causes.push(cause);
                }
            }
        }
        // Before a link that was followed at once changes both.
        let visit = visit.map(|number| (number, place.address(), tab.title.clone()));
        // A link is only a request, and nothing a page asks for ever goes to the system
        // engine. The first one allowed wins; clicks after it were on a page on its way
        // out.
        let refused = links.iter().find_map(|link| link.as_ref().err().copied());
        match links.into_iter().find_map(Result::ok) {
            Some(place) if own.stopped().is_none() => {
                window.notice.clear();
                if let Err(message) = own.follow(place) {
                    window.notice = message;
                }
                follow_own_page(tab);
            }
            None if let Some(refused) = refused => window.notice = refused.into(),
            _ => {}
        }
        // The site answered, maybe from another address, or did not.
        if moved {
            follow_own_page(tab);
        }
        if let Some((number, url, title)) = visit
            && let Err(message) = self.record_visit(id, number, url, title)
        {
            self.notice = message.into();
        }
        for cause in causes {
            self.diagnostics.record(match cause {
                Cause::Crashed => DiagnosticCode::PageProcessCrashed,
                Cause::BadMessage => DiagnosticCode::PageProcessBadMessage,
                Cause::BrokenStructure => DiagnosticCode::PageStructureBroken,
                Cause::Lockdown => DiagnosticCode::PageLockdownFailed,
                Cause::OverMemory => DiagnosticCode::PageProcessOverMemory,
                Cause::LowMemory => DiagnosticCode::PageProcessLowMemory,
                Cause::Hung => DiagnosticCode::PageProcessHung,
            });
        }
        // The stopped page takes the page area's place, and its keyboard, but
        // never the keyboard of the library or tab column in use.
        if self.effective_panel() != panel {
            let shown = if had_keyboard {
                self.activate()
            } else {
                self.show_selected()
            };
            if shown.is_err() {
                self.diagnostics.record(DiagnosticCode::CommandFailed);
            }
            // The address field may be what had the keyboard in the toolbar before, and
            // takes it back with the toolbar, although nobody types there.
            if had_keyboard && self.effective_panel() == Some(Panel::Instead) {
                self.render();
                let _ = self.toolbar.evaluate_script("window.startInstead()");
            }
        }
        match copied {
            Some(Ok(text)) => match crate::native_clipboard::write_page_text(&text) {
                Ok(())
                    if [own_tab::NOT_COPIED, own_tab::TOO_LONG_TO_COPY]
                        .contains(&self.notice.as_str()) =>
                {
                    self.notice.clear();
                }
                Ok(()) => {}
                Err(error) => self.notice = error.to_string(),
            },
            Some(Err(NotCopied::NoAnswer)) => self.notice = own_tab::NOT_COPIED.into(),
            Some(Err(NotCopied::TooLong)) => self.notice = own_tab::TOO_LONG_TO_COPY.into(),
            None => {}
        }
        for (place, opens) in beside {
            if let Err(error) = self.open_own_tab_beside(place, opens) {
                self.notice = error.to_string();
            }
        }
        if let Some((menu, at)) = menu {
            self.open_page_menu(id, menu, at);
        }
        if let Some(line) = marked_line {
            let _ = self.toolbar.evaluate_script(&ui::marked_line_script(&line));
        }
        // The title is saved with the session.
        self.persist();
        self.render();
    }

    /// Opens `place`, to which a link of the selected own-engine tab leads, in a new tab in
    /// front of it, or behind it.
    fn open_own_tab_beside(
        &mut self,
        place: Place,
        opens: Opens,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let from = self.tabs.active().map(|tab| tab.id);
        self.open_own_tab(place)?;
        if opens == Opens::InFront {
            // Closing it leads back, as with a page's new window in the system engine.
            if let Some(tab) = self.tabs.active_mut() {
                tab.content.opener = from;
            }
            return self.activate();
        }
        if let Some(from) = from {
            self.tabs.select(from);
        }
        self.show_selected()
    }

    /// Takes the selected own-engine tab somewhere, by a typed address or a forward.
    fn go_in_own_engine(
        &mut self,
        go: impl FnOnce(&crate::own_tab::OwnTab) -> Result<(), String>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.panel = None;
        if let Some(tab) = self.tabs.active_mut()
            && let Some(own) = tab.content.engine.own()
        {
            let gone = go(own);
            follow_own_page(tab);
            gone?;
        }
        self.activate()?;
        // What was pressed or typed in still has the keyboard, or gets it back with the
        // toolbar; a refusal page starts at its heading, also when the same address is
        // refused again.
        if self.effective_panel() == Some(Panel::Instead) {
            self.render();
            self.toolbar.evaluate_script("window.startInstead()")?;
        }
        Ok(())
    }

    /// The button beside the notice that a page cannot be printed: the system engine can.
    fn way_to_print(&self) -> Option<WayOn> {
        let (id, page) = self.not_printed.as_ref()?;
        let tab = self.tabs.active().filter(|tab| tab.id == *id)?;
        let own = tab.content.engine.own()?;
        let is_there = own.goes_by_page() && own.place_shown() == *page;
        (is_there && self.notice == crate::own_tab::NO_PRINT)
            .then(|| own.way_to_system_engine())
            .flatten()
    }

    /// The engine that `tab`'s page can be opened in instead, and what to open there: the
    /// own engine for a website while the switch is on, the system engine for an own-engine
    /// page that has a way there.
    fn elsewhere(&self, tab: &Tab<Page>) -> Option<(OtherEngine, Place)> {
        let Some(own) = tab.content.engine.own() else {
            let place = Place::website(&tab.url).filter(|_| self.own_engine_on())?;
            return Some((OtherEngine::Own, place));
        };
        let is_offered = own.way_to_system_engine() == Some(WayOn::OpenInSystemEngine);
        is_offered.then(|| (OtherEngine::System, own.place_shown()))
    }

    /// Opens a website that a tab of the system engine shows or links to in a new
    /// own-engine tab in front. That tab stays as it is.
    fn open_in_own_engine(&mut self, place: Place) -> Result<(), Box<dyn std::error::Error>> {
        self.notice.clear();
        self.panel = None;
        self.open_own_tab_beside(place, Opens::InFront)
    }

    /// Opens this address, which an own-engine tab is about or links to, in a new tab of the
    /// system engine in front. The own-engine tab stays as it is.
    fn open_in_system_engine(&mut self, url: String) -> Result<(), Box<dyn std::error::Error>> {
        self.notice.clear();
        self.panel = None;
        self.open_tab(url)?;
        self.activate()
    }

    /// What the menu over the page is about, as long as the selected tab goes by that page.
    /// Once another page is there, or a refusal page or stopped page, whose buttons alone say
    /// what may be done, it is about nothing.
    fn page_menu_now(&self) -> Option<&PageMenu> {
        let (id, menu) = self.page_menu.as_ref()?;
        let own = self.tabs.active().filter(|tab| tab.id == *id)?;
        let own = own.content.engine.own()?;
        let is_there = own.instead().is_none() && menu.is_of(&own.place_shown());
        is_there.then_some(menu)
    }

    /// Has the toolbar page open the menu over the page of own-engine tab `id`, at a point of
    /// its page area. The toolbar learns only what the menu offers, not what it is about.
    fn open_page_menu(&mut self, id: TabId, menu: PageMenu, (x, y): (f64, f64)) {
        let Some(tab) = self.tabs.active().filter(|tab| tab.id == id) else {
            return;
        };
        let (back, forward) = tab.content.engine.history();
        let own = tab.content.engine.own();
        let plan = self.current_layout();
        // Something else is in the page area's place.
        if self.effective_panel().is_some() {
            return;
        }
        let Some(page) = plan.page else { return };
        let script = ui::page_menu_script(&ui::OpenPageMenu {
            x: page.0 + x - plan.toolbar.0,
            y: page.1 + y - plan.toolbar.1,
            bottom: page.1 + page.3 - plan.toolbar.1,
            back,
            forward,
            select_all: own.is_some_and(crate::own_tab::OwnTab::is_ready),
            find: own.is_some_and(crate::own_tab::OwnTab::can_find),
            offers: menu.offers(),
        });
        self.page_menu = Some((id, menu));
        if self.toolbar.evaluate_script(&script).is_err() {
            self.diagnostics.record(DiagnosticCode::CommandFailed);
        }
    }

    /// Opens the tabs of a saved or closed window again and selects the one that was. A
    /// tab that the own engine cannot open becomes a new-tab page that stands for it, and a
    /// notice says why;
    /// any other that cannot open is left out, and the first such error returned.
    fn restore_tabs(
        &mut self,
        window: &storage::WindowSnapshot,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut result = Ok(());
        let mut selected = None;
        for (index, kept) in window.kept_tabs().enumerate() {
            let is_own = matches!(kept, KeptTab::Own(_));
            let mut opened = self.open_kept(kept.clone());
            if let (KeptTab::Own(place), Err(error)) = (kept, &opened) {
                self.notice = error.to_string();
                opened = self.open_tab(navigation::HOME.into());
                if opened.is_ok()
                    && let Some(tab) = self.tabs.active_mut()
                {
                    tab.content.stands_for = Some(place);
                }
            }
            if let Err(error) = opened {
                result = result.and(Err(error));
                continue;
            }
            let Some(tab) = self.tabs.active_mut() else {
                continue;
            };
            tab.pinned = window.pinned.get(index).copied().unwrap_or(false);
            tab.keep_awake = window.keep_awake.get(index).copied().unwrap_or(false);
            // A refusal page, and a new-tab page in the tab's place, have their own title.
            let own = tab.content.engine.own();
            let is_page = own.map_or(!is_own, |own| own.refused().is_none());
            if let Some(title) = window.titles.get(index).filter(|_| is_page) {
                tab.title.clone_from(title);
            }
            if index == window.active {
                selected = Some(tab.id);
            }
        }
        if let Some(id) = selected.or(self.tabs.items.first().map(|tab| tab.id)) {
            self.tabs.select(id);
        }
        result
    }

    /// Opens a tab in the engine it was in. An address of the own engine goes through
    /// every check again, and never to the system engine, which nobody asked for.
    fn open_kept(&mut self, tab: KeptTab) -> Result<(), Box<dyn std::error::Error>> {
        match tab {
            KeptTab::System(url) => self.open_tab(url),
            KeptTab::Own(place) => self.open_own_tab(place),
        }
    }

    fn open_tab(&mut self, url: String) -> Result<(), Box<dyn std::error::Error>> {
        let url = if url == "about:blank" || url == navigation::HOME {
            url
        } else {
            navigation::address(&url)?
        };
        if url.len() > 8192 {
            return Err("The tab address is too long.".into());
        }
        if self.tabs.items.len() >= MAX_TABS {
            return Err("The 64-tab limit has been reached.".into());
        }
        let page = self.prepare_page(&url)?;
        self.tabs.push(url, page)?;
        Ok(())
    }

    fn prepare_page(&mut self, url: &str) -> Result<Page, Box<dyn std::error::Error>> {
        self.prepare_related(url, None)
    }
    fn prepare_related(
        &mut self,
        url: &str,
        environment: Option<
            webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment,
        >,
    ) -> Result<Page, Box<dyn std::error::Error>> {
        let id = self.tabs.next_id();
        let engine = self.build_engine(id, environment.clone())?;
        if self.ready && environment.is_none() {
            engine.load(&content_target(url)?)?;
        }
        let state = State {
            url: url.into(),
            loading: true,
            message: "Connecting…".into(),
            ..State::default()
        };
        Ok(Page {
            engine: TabEngine::System(engine),
            state,
            lifecycle: Lifecycle::default(),
            opener: None,
            leaving_for_home: false,
            stands_for: None,
            forms: Forms::default(),
        })
    }

    fn build_engine(
        &mut self,
        id: TabId,
        environment: Option<
            webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment,
        >,
    ) -> Result<Engine, Box<dyn std::error::Error>> {
        let autofill = self.autofill();
        let engine = Engine::new(
            &self.windows[self.current].window,
            &mut self.content_context,
            self.proxy.clone(),
            id,
            self.downloads.clone(),
            self.permissions.clone(),
            engine::Options {
                private: self.private,
                environment,
                autofill,
            },
        )?;
        engine::accelerators(&engine.view, self.proxy.clone())?;
        native_popup::install(&engine.view, self.popups.clone(), self.proxy.clone(), id)?;
        if !self.private {
            // Asked again whenever a menu opens. Without its item the page still works.
            self.own_engine_offered.set(self.own_engine_on());
            let offered = self.own_engine_offered.clone();
            let _ = crate::native_menu::install(&engine.view, offered, self.proxy.clone(), id);
        }
        if self.counts_blocked() {
            // Without the count the shield says it is unavailable; the page still works.
            let _ =
                native_shield::watch(&engine.view, engine.blocked.clone(), self.proxy.clone(), id);
        }
        Ok(engine)
    }

    /// The shield asked for an extension's popup (see `Command::OpenExtensionPopup`).
    /// The popup is built once the page answers which document it shows, so the
    /// popup acts on that page.
    fn open_extension_popup(&mut self, id: String, right: f64, top: f64) {
        // A press on the shield while the popup is open closes it: either it is
        // still open, or the press took its focus and closed it a moment ago.
        let closed = self.close_extension_popup(false);
        let blurred = self
            .popup_blurred
            .take()
            .filter(|(at, _)| at.elapsed() < MENU_FOCUS_GRACE)
            .map(|(_, closed)| closed);
        if closed.as_ref() == Some(&id) || blurred.as_ref() == Some(&id) {
            self.render();
            return;
        }
        let path = self.extension_popups.get(&id).cloned().flatten();
        let enabled = self.extensions.iter().any(|e| e.id == id && e.enabled);
        let address = path
            .as_deref()
            .and_then(|path| native_extension_popup::address(&id, path));
        let Some(address) =
            address.filter(|_| enabled && !self.private && right.is_finite() && top.is_finite())
        else {
            return;
        };
        self.popup_tickets += 1;
        let ticket = self.popup_tickets;
        let Some(tab) = self.windows[self.current].tabs.active() else {
            return;
        };
        let Some(engine) = tab.content.engine.system() else {
            return;
        };
        let tab_id = tab.id;
        let proxy = self.proxy.clone();
        // Two tabs can show the same address; the document's time origin tells
        // them apart. Without an answer the popup still opens.
        let asked =
            engine
                .view
                .evaluate_script_with_callback("performance.timeOrigin", move |value| {
                    let origin = value.trim().parse::<f64>().ok();
                    let _ = proxy.send_event(Event::ExtensionPopupTarget(ticket, origin));
                });
        if asked.is_err() {
            let _ = self
                .proxy
                .send_event(Event::ExtensionPopupTarget(ticket, None));
        }
        let left = self.current_layout().toolbar.0;
        self.last_popup = ticket;
        self.extension_popup = Some(ExtensionPopup {
            ticket,
            extension: id,
            tab: tab_id,
            address,
            anchor: (left + right, top),
            view: None,
            shown: false,
        });
        self.render();
    }

    /// Build the popup view once its page is known.
    fn extension_popup_target(&mut self, ticket: u64, origin: Option<f64>) {
        let current = self.current;
        let window = &self.windows[current];
        let Some(popup) = window
            .extension_popup
            .as_ref()
            .filter(|p| p.ticket == ticket && p.view.is_none())
        else {
            return;
        };
        let page = window
            .tabs
            .items
            .iter()
            .find(|t| t.id == popup.tab)
            .and_then(|t| page_url(&t.content.engine));
        let Some(page) = page else {
            self.close_extension_popup(false);
            self.render();
            return;
        };
        let size = window
            .window
            .inner_size()
            .to_logical::<f64>(window.window.scale_factor());
        let bounds = native_extension_popup::place(
            popup.anchor.0,
            popup.anchor.1,
            (
                native_extension_popup::START_WIDTH,
                native_extension_popup::START_HEIGHT,
            ),
            (size.width, size.height),
        );
        let address = popup.address.clone();
        let script = native_extension_popup::shim(&page, origin);
        let built = native_extension_popup::open(
            &self.windows[current].window,
            &mut self.content_context,
            self.proxy.clone(),
            ticket,
            &address,
            &script,
            bounds,
        );
        match built {
            Ok(view) => {
                if let Some(popup) = &mut self.windows[current].extension_popup {
                    popup.view = Some(view);
                }
            }
            Err(_) => {
                self.close_extension_popup(false);
                self.notice = "The extension's popup could not open.".into();
                self.render();
            }
        }
    }

    /// The popup reported its size (shown the first time), asked to close, or
    /// lost focus to a press elsewhere.
    fn extension_popup_report(&mut self, ticket: u64, report: native_extension_popup::Report) {
        use native_extension_popup::Report;
        if let Report::Link(url) = report {
            if ticket == self.last_popup {
                self.close_extension_popup(false);
                let opened = self.open_tab(url).and_then(|()| self.activate());
                if let Err(error) = opened {
                    self.notice = error.to_string();
                }
                self.persist();
                self.render();
            }
            return;
        }
        if !self
            .extension_popup
            .as_ref()
            .is_some_and(|p| p.ticket == ticket)
        {
            return;
        }
        match report {
            Report::Close => {
                self.close_extension_popup(true);
                self.render();
            }
            Report::Link(_) => {}
            Report::Blur => {
                if let Some(closed) = self.close_extension_popup(false) {
                    self.popup_blurred = Some((Instant::now(), closed));
                }
                self.render();
            }
            Report::Size(width, height) => {
                let window = &mut self.windows[self.current];
                let scale = window.window.scale_factor();
                let room = window.window.inner_size().to_logical::<f64>(scale);
                let page = window
                    .tabs
                    .active()
                    .and_then(|tab| tab.content.engine.system())
                    .map(|engine| &engine.view);
                let Some(popup) = &mut window.extension_popup else {
                    return;
                };
                let Some(view) = &popup.view else {
                    return;
                };
                let bounds = native_extension_popup::place(
                    popup.anchor.0,
                    popup.anchor.1,
                    (width, height),
                    (room.width, room.height),
                );
                let size = bounds.size.to_logical::<f64>(scale);
                let placed = view.set_bounds(bounds).is_ok()
                    && (popup.shown || view.set_visible(true).is_ok());
                // Above the page and the toolbar, with the dropdowns' rounded corners.
                let siblings: Vec<&WebView> = page.into_iter().chain([&window.toolbar]).collect();
                let raised = engine::clip_view(
                    view,
                    &siblings,
                    Some(&[engine::ClipArea {
                        x: 0.0,
                        y: 0.0,
                        width: size.width,
                        height: size.height,
                        radius: 8.0,
                    }]),
                    scale,
                );
                if !popup.shown && placed {
                    popup.shown = true;
                    let _ = view.focus();
                }
                if !placed || raised.is_err() {
                    self.diagnostics.record(DiagnosticCode::CommandFailed);
                }
            }
        }
    }

    /// Close this window's extension popup, if one is open, and say whose it was.
    /// `refocus` hands the keyboard back to the page (the popup closed itself).
    fn close_extension_popup(&mut self, refocus: bool) -> Option<String> {
        let window = &mut self.windows[self.current];
        let popup = window.extension_popup.take()?;
        if let Some(view) = popup.view {
            let _ = view.set_visible(false);
            if window.retired_popups.len() >= 4 {
                window.retired_popups.remove(0);
            }
            window
                .retired_popups
                .push((Instant::now() + RETIRE_DELAY, view));
            if refocus && let Some(tab) = window.tabs.active() {
                let _ = tab.content.engine.focus();
            }
        }
        Some(popup.extension)
    }

    /// Hide a closed tab's view now and destroy it after `RETIRE_DELAY`.
    fn retire(&mut self, page: Page) {
        // A view that cannot be hidden is already unusable; it is still only dropped.
        let _ = page.engine.set_visible(false);
        // Only views have to wait; this one's requests and processes end now.
        if let Some(own) = page.engine.own() {
            own.close();
        }
        if self.retired.len() >= MAX_RETIRED {
            self.retired.remove(0);
        }
        self.retired.push((Instant::now() + RETIRE_DELAY, page));
    }

    /// Destroy retired views whose delay has passed. Returns the next deadline.
    fn reap_retired(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let before: usize = self.windows.iter().map(|w| w.retired.len()).sum::<usize>()
            + self.closing_windows.len();
        for window in &mut self.windows {
            window.retired.retain(|(deadline, _)| *deadline > now);
            window
                .retired_popups
                .retain(|(deadline, _)| *deadline > now);
            if window
                .retired_toolbar
                .as_ref()
                .is_some_and(|(deadline, _)| *deadline <= now)
            {
                window.retired_toolbar = None;
            }
        }
        self.closing_windows.retain(|(deadline, _)| *deadline > now);
        let after: usize = self.windows.iter().map(|w| w.retired.len()).sum::<usize>()
            + self.closing_windows.len();
        if after != before {
            // Engine data clearing waits until no document of a closed tab remains.
            self.start_engine_clear();
        }
        self.windows
            .iter()
            .flat_map(|w| {
                w.retired
                    .first()
                    .map(|(deadline, _)| *deadline)
                    .into_iter()
                    .chain(w.retired_toolbar.as_ref().map(|(deadline, _)| *deadline))
                    .chain(w.retired_popups.first().map(|(deadline, _)| *deadline))
            })
            .chain(self.closing_windows.first().map(|(deadline, _)| *deadline))
            .min()
    }

    /// Write navigation failures that no download request claimed within the delay
    /// (all of them when `flush` is set). Returns the next deadline.
    fn record_navigation_failures(&mut self, flush: bool) -> Option<Instant> {
        let now = Instant::now();
        let before = self.unrecorded_failures.len();
        self.unrecorded_failures
            .retain(|(deadline, _)| !flush && *deadline > now);
        for _ in self.unrecorded_failures.len()..before {
            self.diagnostics.record(DiagnosticCode::NavigationFailed);
        }
        self.unrecorded_failures
            .first()
            .map(|(deadline, _)| *deadline)
    }

    /// A navigation turned into a download. WebView2 has just reported that
    /// navigation as aborted, but the tab still shows its previous, intact document.
    fn download_requested(&mut self, tab_id: TabId) {
        self.notice.clear();
        // Only the newest failure of this tab is the download's own abort.
        if let Some(index) = self
            .unrecorded_failures
            .iter()
            .rposition(|(_, id)| *id == tab_id)
        {
            self.unrecorded_failures.remove(index);
        }
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.content.state.loading = false;
            tab.content.state.failed = false;
            tab.content.state.message = "Download handed to manager.".into();
        }
    }

    fn process_failed(&mut self, id: TabId, failure: crate::native_activity::Failure) {
        use crate::native_activity::Failure;
        match failure {
            // Every view of the profile reports this once; recover a single time.
            Failure::Browser => self.engine_lost = true,
            Failure::Renderer => {
                self.diagnostics.record(DiagnosticCode::RendererFailed);
                self.page_event(
                    id,
                    PageEvent::Error(
                        "This page's WebView2 process failed. Use Reload to recover it; unsaved page changes may be lost."
                            .into(),
                    ),
                );
            }
            Failure::Unresponsive => {
                if self.tabs.items.iter().any(|tab| tab.id == id) {
                    self.notice =
                        "A page is not responding. Wait for it, or use Reload or close its tab."
                            .into();
                }
            }
            // WebView2 restarts these helpers itself; the page is still usable.
            Failure::Helper => {}
        }
    }

    /// Admit the terminal alert once for this window, including across replacements.
    fn toolbar_alert(&mut self) {
        if self.toolbar_alert_shown {
            return;
        }
        self.toolbar_alert_shown = true;
        #[cfg(test)]
        {
            self.toolbar_alerts += 1;
        }
        toolbar_unrecoverable(&self.window);
    }

    /// Recover only the current toolbar, preserving the separate content engine.
    fn toolbar_failed(&mut self, source: u64, failure: crate::native_activity::Failure) {
        use crate::native_activity::Failure;
        if source != self.toolbar_source || failure == Failure::Helper {
            return;
        }
        if failure == Failure::Unresponsive {
            if self.toolbar_probe.is_none() && !self.toolbar_alert_shown {
                self.toolbar_checks += 1;
                let ticket = self.toolbar_checks;
                self.toolbar_probe = Some((Instant::now() + TOOLBAR_RESPONSE_GRACE, ticket));
                let proxy = self.proxy.clone();
                // Probe only our fixed local toolbar. A queued successful response cancels
                // recovery; repeated hang reports cannot postpone the deadline.
                let _ = self
                    .toolbar
                    .evaluate_script_with_callback("true", move |value| {
                        if value == "true" {
                            let _ = proxy.send_event(Event::ToolbarResponsive(source, ticket));
                        }
                    });
            }
            return;
        }
        self.toolbar_probe = None;
        self.diagnostics.record(DiagnosticCode::ToolbarFailed);
        if !admit_engine_restart(&mut self.toolbar_restarts, Instant::now()) {
            self.toolbar_alert();
            return;
        }
        let next_source = next_toolbar_source();
        let focused = self.is_focused();
        let toolbar = match build_toolbar(
            &self.windows[self.current].window,
            &mut self.toolbar_context,
            &self.proxy,
            self.private,
            next_source,
            focused,
            ViewRole::Toolbar,
        ) {
            Ok(toolbar) => toolbar,
            Err(_) => {
                self.toolbar_alert();
                return;
            }
        };
        let failed = std::mem::replace(&mut self.toolbar, toolbar);
        self.toolbar_source = next_source;
        // A view that cannot be hidden is already unusable; it is still only dropped.
        let _ = failed.set_visible(false);
        // Restarts are bounded, so at most one failed toolbar waits at a time in
        // practice; a newer one replaces (and destroys) an older one.
        self.retired_toolbar = Some((Instant::now() + RETIRE_DELAY, failed));
        // The new toolbar announces itself with `Command::Ready`, which re-renders.
        self.last_render.borrow_mut().clear();
        self.notice =
            "The browser toolbar stopped and was restarted. Open tabs were not affected.".into();
        let _ = self.resize();
    }

    /// Replace every content view after the shared browser process ended. Tab
    /// identity, order, pins and addresses are kept; documents are reloaded.
    fn recover_engine(&mut self) {
        self.engine_lost = false;
        self.diagnostics.record(DiagnosticCode::EngineRestarted);
        if !admit_engine_restart(&mut self.engine_restarts, Instant::now()) {
            self.notice = "The browser engine keeps stopping and was not restarted again. Restart Rust Browser; open tabs are saved.".into();
            return;
        }
        // Deferrals and operations of the ended process can no longer complete.
        self.permissions.borrow_mut().cancel_all();
        self.popups.borrow_mut().clear();
        self.closing_windows.clear();
        let current = self.current;
        let mut failed = false;
        for window in 0..self.windows.len() {
            self.current = window;
            failed |= self.recover_window();
        }
        self.current = current;
        // Startup security initialization was lost with the old process.
        if !self.ready && self.reset_engine_permissions().is_err() {
            failed = true;
        }
        for window in 0..self.windows.len() {
            self.current = window;
            self.notice = if failed {
                "The browser engine stopped and could not be fully restarted. Restart Rust Browser; open tabs are saved."
            } else {
                "The browser engine stopped unexpectedly and was restarted. Open pages were reloaded; unsaved page work and unfinished downloads may be lost."
            }
            .into();
        }
        self.current = current;
    }

    /// Rebuild the views of the window being handled, keeping its tabs, order,
    /// pins and selection. Returns whether anything failed.
    fn recover_window(&mut self) -> bool {
        self.retired.clear();
        self.fullscreen = None;
        set_window_fullscreen(&self.window, false);
        let mut failed = false;
        for index in 0..self.tabs.items.len() {
            // Own-engine tabs have their own page processes, which go on.
            if self.tabs.items[index].content.engine.own().is_some() {
                continue;
            }
            let id = self.tabs.items[index].id;
            match self.build_engine(id, None) {
                Ok(engine) => {
                    let ready = self.ready;
                    let tab = &mut self.tabs.items[index];
                    let loaded = !ready
                        || content_target(&tab.url)
                            .map_err(Box::<dyn std::error::Error>::from)
                            .and_then(|target| engine.load(&target))
                            .is_ok();
                    failed |= !loaded;
                    let stands_for = tab.content.stands_for.take();
                    tab.content = Page {
                        engine: TabEngine::System(engine),
                        state: State {
                            url: tab.url.clone(),
                            loading: loaded,
                            failed: !loaded,
                            message: if loaded {
                                "Connecting…"
                            } else {
                                "Error: This tab could not be reloaded."
                            }
                            .into(),
                            ..State::default()
                        },
                        lifecycle: Lifecycle::default(),
                        opener: None,
                        leaving_for_home: false,
                        stands_for,
                        forms: Forms::default(),
                    };
                }
                Err(_) => failed = true,
            }
        }
        failed | self.activate().is_err()
    }

    /// The browser page the toolbar shows in place of the selected tab's page:
    /// the one opened over it, else the tab's own new-tab, refusal or stopped page.
    fn effective_panel(&self) -> Option<Panel> {
        self.panel.or_else(|| {
            let tab = self.tabs.active()?;
            if tab.url == navigation::HOME {
                Some(Panel::NewTab)
            } else {
                let instead = tab.content.engine.own()?.instead();
                instead.map(|_| Panel::Instead)
            }
        })
    }

    fn open_popup(&mut self, ticket: u64) -> Result<(), Box<dyn std::error::Error>> {
        let Some(request) = self.popups.borrow_mut().take(ticket) else {
            return Ok(());
        };
        if !self.ready
            || self.clearing.is_some()
            || self.tabs.items.len() >= MAX_TABS
            || !self.tabs.items.iter().any(|t| t.id == request.source)
        {
            return Err("Popup could not be opened safely.".into());
        }
        let mut page = self.prepare_related(&request.url, Some(request.environment.clone()))?;
        page.opener = Some(request.source);
        // A popup is always built by the system engine (`prepare_related`).
        let engine = page.engine.system().ok_or(NO_SYSTEM_TAB)?;
        request.attach(&engine.view)?;
        crate::native_activity::watch_resources(&engine.view, engine.activity.clone())?;
        let url = request.url.clone();
        // Its first page waits for the login helper, like any new view's.
        engine.open_window(request);
        self.tabs.push(url, page)?;
        self.panel = None;
        self.activate()?;
        self.persist();
        Ok(())
    }

    /// The current layout of the window being handled.
    fn current_layout(&self) -> Layout {
        let size = self
            .window
            .inner_size()
            .to_logical::<f64>(self.window.scale_factor());
        let window = &self.windows[self.current];
        // A fullscreen page takes the whole screen: no toolbar, tab column or
        // library. A dropdown or panel opened from a shortcut brings the toolbar back.
        let fullscreen = window.fullscreen.is_some();
        let panel = self.effective_panel();
        let full = if self.panel.is_some() || (self.menu_open && panel.is_some()) {
            Full::Cover
        } else if self.menu_open {
            Full::Dropdown
        } else if matches!(panel, Some(Panel::NewTab | Panel::Instead)) {
            Full::NewTab
        } else if self.find_bar().is_some() {
            Full::Dropdown
        } else if fullscreen {
            Full::Bare
        } else {
            Full::None
        };
        layout(
            size.width,
            size.height,
            self.chrome_height,
            self.settings.vertical_tabs && window.tabs_view.is_some() && !fullscreen,
            window
                .library_panel
                .filter(|_| window.library_view.is_some() && !fullscreen)
                .map(|_| window.library_width),
            full,
        )
    }

    /// The selected own-engine tab whose find bar shows. One of another tab waits there, and
    /// one behind a panel comes back with the page.
    fn find_bar(&self) -> Option<(TabId, &crate::own_tab::OwnTab)> {
        if self.effective_panel().is_some() || self.fullscreen.is_some() {
            return None;
        }
        let tab = self.tabs.active()?;
        let own = tab.content.engine.own()?;
        own.finding().map(|_| (tab.id, own))
    }

    /// Lays the window out again if the find bar came or went, and gives the toolbar page the
    /// words of a tab whose bar it did not show before.
    fn show_find_bar(&self) {
        let window = &self.windows[self.current];
        let bar = self.find_bar();
        let id = bar.map(|(id, _)| id);
        let before = window.find_shown.replace(id);
        if before == id {
            return;
        }
        if id.is_none() {
            window.find_area.set(None);
        }
        let mut worked = before.is_some() == id.is_some() || self.resize().is_ok();
        if let Some((_, own)) = bar {
            let words = ui::find_words_script(&own.last_words());
            worked &= self.toolbar.evaluate_script(&words).is_ok();
        }
        if !worked {
            self.diagnostics.record(DiagnosticCode::CommandFailed);
        }
    }

    fn resize(&self) -> Result<(), Box<dyn std::error::Error>> {
        let at = |(x, y, w, h): (f64, f64, f64, f64)| Rect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(w.max(1.0), h.max(1.0)).into(),
        };
        let plan = self.current_layout();
        // A fullscreen page hides the toolbar (zero height) rather than covering it;
        // while the page is first named, the toolbar shows only that notice.
        let chrome_shown = plan.toolbar.3 > 0.0;
        let notice = self.fullscreen_notice_shown(&plan);
        if chrome_shown {
            self.toolbar.set_bounds(at(plan.toolbar))?;
        } else if let Some(area) = notice {
            self.toolbar.set_bounds(at((
                plan.toolbar.0,
                0.0,
                plan.toolbar.2,
                area.y + area.height,
            )))?;
        }
        self.toolbar.set_visible(chrome_shown || notice.is_some())?;
        self.clip_toolbar(&plan);
        if let Some(tab) = self.tabs.active()
            && let Some((x, y, width, height)) = plan.page
        {
            if let Some(own) = tab.content.engine.own() {
                own.set_scale(self.window.scale_factor());
            }
            tab.content.engine.set_area(PageArea {
                x,
                y,
                width,
                height,
            })?;
        }
        let window = &self.windows[self.current];
        for (side, place) in [
            (&window.tabs_view, plan.tabs),
            (&window.library_view, plan.library),
        ] {
            if let Some(side) = side {
                if let Some(place) = place {
                    side.view.set_bounds(at(place))?;
                }
                side.view.set_visible(place.is_some())?;
            }
        }
        Ok(())
    }

    /// The fullscreen notice's area in the toolbar view, while a fullscreen page
    /// (the toolbar otherwise hidden) is being named.
    fn fullscreen_notice_shown(&self, plan: &Layout) -> Option<engine::ClipArea> {
        let window = &self.windows[self.current];
        (plan.toolbar.3 == 0.0
            && window.fullscreen.is_some()
            && window
                .fullscreen_notice
                .as_ref()
                .is_some_and(|(until, _)| *until > Instant::now()))
        .then(|| fullscreen_notice_area(plan.toolbar.2))
    }

    /// Name the page that just entered fullscreen, or forget the notice when
    /// fullscreen ends.
    fn update_fullscreen_notice(&mut self) {
        let window = &mut self.windows[self.current];
        window.fullscreen_notice = window.fullscreen.and_then(|id| {
            let tab = window.tabs.items.iter().find(|t| t.id == id)?;
            Some((
                Instant::now() + FULLSCREEN_NOTICE,
                fullscreen_host(&tab.url),
            ))
        });
    }

    /// Tells and saves the titles whose turn has come. Returns when the next one's comes.
    fn pass_titles_on(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let is_saved = self.titles_saved.has_come(now);
        let mut is_told = false;
        for window in &self.windows {
            is_told |= window.told_titles.borrow_mut().turns.has_come(now);
        }
        if is_saved {
            self.persist();
        }
        if is_saved || is_told {
            self.render_all();
        }
        self.windows
            .iter()
            .filter_map(|window| window.told_titles.borrow().turns.due())
            .chain(self.titles_saved.due())
            .min()
    }

    /// Hide the pages kept up for a tab switch once their time is up. Returns the
    /// next deadline.
    fn finish_handovers(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        for window in &mut self.windows {
            let Some((until, id)) = window.outgoing else {
                continue;
            };
            if until > now {
                next = Some(next.map_or(until, |n| n.min(until)));
                continue;
            }
            // An own-engine tab gave its picture up while it was hidden: the old
            // page covers it until the new one is there.
            let longest = until + (HANDOVER_LONGEST - HANDOVER);
            if longest > now && window.awaits_picture() {
                next = Some(next.map_or(longest, |n| n.min(longest)));
                continue;
            }
            window.outgoing = None;
            if window.shown_page != Some(id)
                && let Some(tab) = window.tabs.items.iter().find(|t| t.id == id)
                && tab.content.engine.set_visible(false).is_err()
            {
                self.diagnostics.record(DiagnosticCode::CommandFailed);
            }
        }
        next
    }

    /// Hide fullscreen notices whose time is up. Returns the next deadline.
    fn expire_fullscreen_notices(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let current = self.current;
        let mut next: Option<Instant> = None;
        for index in 0..self.windows.len() {
            let Some((until, _)) = self.windows[index].fullscreen_notice else {
                continue;
            };
            if until <= now {
                self.current = index;
                self.windows[index].fullscreen_notice = None;
                if self.resize().is_err() {
                    self.diagnostics.record(DiagnosticCode::CommandFailed);
                }
                self.render();
            } else {
                next = Some(next.map_or(until, |n| n.min(until)));
            }
        }
        self.current = current;
        next
    }

    /// Over a webpage, an open dropdown's toolbar shows only the chrome and the
    /// dropdown (in its rounded shape); anywhere else it is unclipped.
    fn clip_toolbar(&self, plan: &Layout) {
        let window = &self.windows[self.current];
        let finds = self.find_bar().is_some();
        let clip = (window.menu_open || finds)
            && plan.page.is_some()
            && plan.toolbar.3 > self.chrome_height;
        let find_area = window.find_area.get().filter(|_| finds);
        let notice = self.fullscreen_notice_shown(plan);
        let areas = notice.map(|area| vec![area]).or_else(|| {
            clip.then(|| {
                let chrome = engine::ClipArea {
                    x: 0.0,
                    y: 0.0,
                    width: plan.toolbar.2,
                    height: self.chrome_height,
                    radius: 0.0,
                };
                [Some(chrome), window.menu_area, find_area]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
            })
        });
        let mut siblings: Vec<&WebView> = Vec::new();
        if let Some(engine) = window.tabs.active().and_then(|t| t.content.engine.system()) {
            siblings.push(&engine.view);
        }
        siblings.extend(window.library_view.iter().map(|side| &side.view));
        if engine::clip_view(
            &self.toolbar,
            &siblings,
            areas.as_deref(),
            self.window.scale_factor(),
        )
        .is_err()
        {
            self.diagnostics.record(DiagnosticCode::CommandFailed);
        }
    }

    /// Only the active tab of the focused window may ask for a permission; a
    /// change of tab or of focused window cancels pending requests.
    fn claim_permissions(&mut self) {
        if !self.is_focused() {
            return;
        }
        let next = self.tabs.active().map(|tab| tab.id);
        let mut permissions = self.permissions.borrow_mut();
        if permissions.active != next {
            permissions.cancel_all();
        }
        permissions.active = next;
    }

    /// Shows the selected tab, or the browser page in its place, and gives it
    /// the keyboard.
    fn activate(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.show_selected()?;
        self.focus_active()
    }

    /// Shows the selected tab, or the browser page in its place, and leaves the
    /// keyboard where it is.
    fn show_selected(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        // A popup acts on the tab it opened over; another tab closes it.
        let active = self.tabs.active().map(|t| t.id);
        if self
            .extension_popup
            .as_ref()
            .is_some_and(|p| Some(p.tab) != active)
        {
            self.close_extension_popup(false);
        }
        let fullscreen = self
            .tabs
            .active()
            .filter(|t| page_activity(&t.content.engine).is_some_and(|a| a.fullscreen.get()))
            .map(|t| t.id);
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            set_window_fullscreen(&self.window, fullscreen.is_some());
            self.update_fullscreen_notice();
        }
        self.claim_permissions();
        let active = self.tabs.active_index();
        let panel = self.effective_panel();
        let now = self.started.elapsed();
        let window = &mut self.windows[self.current];
        let incoming = window
            .tabs
            .items
            .get(active)
            .filter(|_| panel.is_none())
            .map(|tab| tab.id);
        // An earlier handover ends now, unless the page shown since has no
        // picture yet: then the page kept in front of it stays in front. The page
        // it kept may also be the one coming back.
        let earlier = window.outgoing.take();
        let cover = earlier
            .filter(|&(_, id)| incoming.is_some_and(|new| new != id) && window.awaits_picture());
        if let Some((_, id)) = earlier
            && cover.is_none()
            && Some(id) != incoming
            && let Some(tab) = window.tabs.items.iter().find(|t| t.id == id)
        {
            tab.content.engine.set_visible(false)?;
        }
        // From one shown page to another, the old one stays on top while the new
        // one draws behind it.
        let handover = cover
            .map(|(_, id)| id)
            .or(window.shown_page)
            .filter(|&id| incoming.is_some() && Some(id) != incoming)
            .and_then(|id| window.tabs.items.iter().position(|t| t.id == id));
        if let (Some(old), Some(new)) = (handover, incoming.map(|_| active))
            && tab_engine::place_behind(
                &window.tabs.items[new].content.engine,
                &window.tabs.items[old].content.engine,
            )
            .is_ok()
        {
            // The same page shown again, as when a menu opens, gets no more time.
            let until = cover
                .filter(|_| window.shown_page == incoming)
                .map_or_else(|| Instant::now() + HANDOVER, |(until, _)| until);
            window.outgoing = Some((until, window.tabs.items[old].id));
        }
        let keep = window.outgoing.map(|(_, id)| id);
        window.shown_page = incoming;
        for (index, tab) in window.tabs.items.iter_mut().enumerate() {
            tab.content.lifecycle.visible(index == active, now);
            if index == active
                && matches!(
                    tab.content.lifecycle.phase,
                    Phase::Sleeping | Phase::Pending | Phase::ResumeFailed
                )
            {
                let result = resume_page(&tab.content.engine);
                tab.content.lifecycle.resumed(result.is_ok());
                if result.is_err() {
                    window.notice="This tab could not resume. Use Wake tab to retry; the page was kept intact.".into();
                }
            }
            if Some(tab.id) != keep {
                tab.content
                    .engine
                    .set_visible(index == active && panel.is_none())?;
            }
        }
        self.resize()
    }

    fn focus_active(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        // WebView2 MoveFocus rejects a minimized parent (E_INVALIDARG). Keep
        // visibility/tab changes, then request focus once Windows restores it.
        self.focus_pending = self.window.is_minimized() == Some(true);
        // Moving page focus inside a background window would bring it forward.
        if self.focus_pending || !self.is_focused() {
            return Ok(());
        }
        // Keys (Escape, arrows) must reach the toolbar that shows an open dropdown,
        // also when it opened without a click.
        if self.effective_panel().is_some() || self.menu_open {
            self.toolbar.focus()?;
        } else if let Some(tab) = self.tabs.active() {
            tab.content.engine.focus()?;
        }
        Ok(())
    }

    /// A window's tabs as saved: local pages and valid addresses only.
    fn window_snapshot(window: &WindowState) -> storage::WindowSnapshot {
        let tabs = &window.tabs.items;
        let title = |tab: &Tab<Page>| -> String {
            if let KeptTab::Own(place) = kept_tab(tab)
                && (place.saved() != place || tab.content.engine.own().is_none())
            {
                return OWN_ENGINE_TAB.into();
            }
            shown_title(&tab.title, 120)
        };
        let mut snapshot = storage::WindowSnapshot {
            active: window.tabs.active_index(),
            pinned: tabs.iter().map(|tab| tab.pinned).collect(),
            titles: tabs.iter().map(title).collect(),
            keep_awake: tabs.iter().map(|tab| tab.keep_awake).collect(),
            ..Default::default()
        };
        for tab in tabs {
            snapshot.push(&kept_tab(tab));
        }
        snapshot
    }

    /// Save every normal window: the most recently focused one in the format 1
    /// fields (what 0.17 restores), the others in `other_windows`, which is left
    /// out if it would make the file larger than every version accepts.
    fn persist(&mut self) {
        if self.private || self.clearing.is_some() {
            return;
        }
        let Some(store) = &self.store else { return };
        let main = self.focused_index();
        let first = Self::window_snapshot(&self.windows[main]);
        let mut others: Vec<usize> = self
            .focus_order
            .iter()
            .filter_map(|id| self.windows.iter().position(|w| w.window.id() == *id))
            .filter(|index| *index != main)
            .collect();
        for index in 0..self.windows.len() {
            if index != main && !others.contains(&index) {
                others.push(index);
            }
        }
        let other_windows = others
            .iter()
            .take(storage::MAX_WINDOWS - 1)
            .map(|index| Self::window_snapshot(&self.windows[*index]))
            .collect();
        let mut snapshot = Snapshot::new(self.settings.clone(), first, other_windows);
        // Least recently focused windows are left out first; say once which.
        let dropped = storage::trim_to_fit(&mut snapshot);
        let kept = snapshot.other_windows.len();
        let unsaved: Vec<usize> = others.iter().copied().skip(kept).take(dropped).collect();
        let ids: Vec<WindowId> = unsaved
            .iter()
            .map(|i| self.windows[*i].window.id())
            .collect();
        if ids.iter().any(|id| !self.unsaved_windows.contains(id)) {
            let labels: Vec<String> = unsaved
                .iter()
                .map(|i| window_label(&self.windows[*i]))
                .collect();
            self.windows[main].notice = unsaved_notice(&labels);
        }
        self.unsaved_windows = ids;
        if let Some(snapshot) = privacy::persistent_snapshot(snapshot, self.private) {
            let mut last = self.last_snapshot.borrow_mut();
            let only_titles = last
                .as_ref()
                .is_some_and(|last| last.differs_only_in_titles(&snapshot));
            if only_titles && !self.titles_saved.take(Instant::now()) {
                // Saved in its turn, from the titles there are then (`pass_titles_on`).
                return;
            }
            self.titles_saved.nothing_waits();
            if last.as_ref() != Some(&snapshot) {
                store.queue(snapshot.clone());
                #[cfg(test)]
                {
                    let [told, saved] = self.told_and_saved.get();
                    self.told_and_saved.set([told, saved + 1]);
                }
                *last = Some(snapshot);
            }
        }
    }

    fn render(&self) {
        let theme = self.settings.theme;
        for window in &self.windows {
            if window.native_theme.replace(Some(theme)) != Some(theme) {
                native_window::apply_theme(&window.window, theme);
                for tab in &window.tabs.items {
                    if let Some(own) = tab.content.engine.own() {
                        own.area().set_surface(native_window::surface(theme));
                    }
                }
            }
        }
        let Some(active) = self.tabs.active() else {
            return;
        };
        let source = page_url(&active.content.engine).unwrap_or_default();
        let indicator_url = if active.url == navigation::HOME && source == "about:blank" {
            navigation::HOME
        } else if active.content.engine.own().is_some() {
            // Its websites are always HTTPS, also where the address typed was not.
            &active.url
        } else {
            source.as_str()
        };
        // A prompt is shown only in the window that holds its tab.
        let (permission_prompt, permission_seconds) = {
            let permissions = self.permissions.borrow();
            match permissions
                .prompt()
                .filter(|p| self.tabs.items.iter().any(|t| t.id == p.tab))
            {
                Some(prompt) => (Some(prompt), permissions.prompt_seconds_left()),
                None => (None, None),
            }
        };
        let layout = self.current_layout();
        // The own engine fills in no forms and keeps no logins.
        let password_host = active
            .content
            .engine
            .system()
            .and_then(|_| rust_browser::logins::origin(&active.url))
            .and_then(|_| url::Url::parse(&active.url).ok())
            .and_then(|url| url.host_str().map(str::to_string));
        let own_warning = self.own_warning().map(|(_, warning)| warning);
        let tabs = self.tabs.items.iter();
        let titles = self
            .told_titles
            .borrow_mut()
            .tell(tabs.map(|tab| (tab.id, tab.title.as_str())), Instant::now());
        let state = ToolbarState {
            zoom_percent: match active.content.engine.own() {
                // A refusal or stopped page does not zoom.
                Some(own) => self.effective_panel().is_none().then(|| own.zoom()),
                None => active
                    .content
                    .engine
                    .system()
                    .and_then(|engine| engine.zoom_factor().ok()),
            }
            .map(|zoom| (zoom * 100.0).round() as u32),
            page_tools: self.effective_panel().is_none() && navigation::allowed(&source),
            settings: &self.settings,
            private: self.private,
            restore_session: self.settings.restore_session,
            security: security::indicator(
                indicator_url,
                active.content.state.loading,
                active.content.state.failed,
            ),
            permission_prompt,
            permission_seconds,
            busy: self.clearing.is_some() || !self.ready,
            page: &active.content.state,
            active_id: active.id,
            search_engine: self.settings.search_engine,
            notice: own_warning
                .as_ref()
                .map_or(self.notice.as_str(), |warning| &warning.text),
            notice_kind: match &own_warning {
                Some(_) => "info",
                None => ui::notice_kind(&self.notice, &self.info_notice),
            },
            notice_way: match &own_warning {
                Some(warning) => warning.way,
                None => self.way_to_print(),
            },
            panel: self.effective_panel(),
            library: &self.library_data,
            library_folder: self.filter.folder,
            history_enabled: self.settings.history_enabled,
            downloads: self.downloads.borrow().records(),
            profiles: self.profile_rows(),
            profile_colors: &rust_browser::profiles::COLORS,
            can_add_profile: !self.private
                && self.profiles.profiles.len() < rust_browser::profiles::MAX_PROFILES,
            own_engine_available: test_pages::AVAILABLE,
            own_page: active.content.engine.own().is_some(),
            own_page_hung: active
                .content
                .engine
                .own()
                .is_some_and(crate::own_tab::OwnTab::hung),
            instead_page: active
                .content
                .engine
                .own()
                .and_then(crate::own_tab::OwnTab::instead),
            instead_forwarded_to: active
                .content
                .engine
                .own()
                .and_then(crate::own_tab::OwnTab::forwarded_to),
            page_menu: self.page_menu_now().is_some(),
            can_find: self.effective_panel().is_none()
                && active
                    .content
                    .engine
                    .own()
                    .is_some_and(crate::own_tab::OwnTab::can_find),
            find: self.find_bar().and_then(|(tab, own)| {
                let page = layout.page?;
                let finding = own.finding()?;
                let found = finding.found.unwrap_or_default();
                Some(ui::FindBar {
                    tab,
                    top: page.1 - layout.toolbar.1,
                    right: page.0 + page.2 - layout.toolbar.0,
                    searched: finding.is_asked,
                    current: found.current,
                    count: finding.found.map(|found| found.count),
                    more: found.more,
                    loading: finding.is_loading,
                    part: finding.is_only_part,
                })
            }),
            menu_open: self.windows[self.current].menu_open,
            library_panel: self.windows[self.current].library_panel,
            vertical_tabs: layout.tabs.is_some(),
            maximized: self.window.is_maximized(),
            fullscreen: self.fullscreen.is_some(),
            fullscreen_notice: self
                .fullscreen_notice_shown(&layout)
                .zip(self.windows[self.current].fullscreen_notice.as_ref())
                .map(|(area, (_, host))| ui::FullscreenNotice {
                    host,
                    x: area.x,
                    y: area.y,
                    width: area.width,
                    height: area.height,
                }),
            controls_in_library: self.fullscreen.is_none()
                && layout.library.is_some_and(|(_, y, _, _)| y == 0.0),
            count_blocked: self.settings.count_blocked,
            // An extension's own panel keeps its site exceptions on Windows.
            shield_site: None,
            passwords: self.password_state(active, &password_host),
            password_import: self.password_import.as_ref(),
            blocked: if self.counts_blocked() {
                active
                    .content
                    .engine
                    .system()
                    .and_then(|engine| engine.blocked.count())
            } else {
                None
            },
            extensions: if self.private {
                Vec::new()
            } else {
                self.extension_rows()
            },
            built_in_blocker: self.built_in_state(),
            extension_popup: self.windows[self.current]
                .extension_popup
                .as_ref()
                .map(|p| p.extension.as_str()),
            diagnostics: (self.panel == Some(Panel::Settings)).then(|| self.diagnostics.snapshot()),
            tabs: self
                .tabs
                .items
                .iter()
                .zip(&titles)
                .map(|(tab, title)| TabState {
                    id: tab.id,
                    title,
                    active: tab.id == active.id,
                    pinned: tab.pinned,
                    keep_awake: tab.keep_awake,
                    phase: tab.content.lifecycle.phase,
                    loading: tab.content.state.loading,
                    favicon: &tab.content.state.favicon,
                    other_engine: self.elsewhere(tab).map(|(engine, _)| engine),
                })
                .collect(),
        };
        if let Some(engine) = active.content.engine.system() {
            engine.blocked.rendered();
        }
        match serde_json::to_string(&state) {
            Ok(json) => {
                let changed = *self.last_render.borrow() != json;
                #[cfg(test)]
                if changed {
                    let [told, saved] = self.told_and_saved.get();
                    self.told_and_saved.set([told + 1, saved]);
                }
                if changed
                    && self
                        .toolbar
                        .evaluate_script(&format!("window.render && window.render({json})"))
                        .is_err()
                {
                    self.diagnostics.record(DiagnosticCode::ToolbarFailed);
                } else {
                    *self.last_render.borrow_mut() = json.clone();
                }
                let window = &self.windows[self.current];
                for side in [&window.tabs_view, &window.library_view]
                    .into_iter()
                    .flatten()
                {
                    if *side.last_render.borrow() != json
                        && side
                            .view
                            .evaluate_script(&format!("window.render && window.render({json})"))
                            .is_ok()
                    {
                        *side.last_render.borrow_mut() = json.clone();
                    }
                }
            }
            Err(_) => self.diagnostics.record(DiagnosticCode::ToolbarFailed),
        }
        self.show_find_bar();
        let prefix = if self.private {
            "Private - "
        } else if active.content.state.loading {
            "Loading… - "
        } else {
            ""
        };
        let page_title = titles[self.tabs.active_index()].trim();
        // With more than one profile, the title (taskbar, Alt+Tab) names it.
        let app = match self.profile_name() {
            Some(name) => format!("Rust Browser - {name}"),
            None => "Rust Browser".into(),
        };
        let title = if page_title.is_empty() || page_title == "New tab" {
            format!("{prefix}{app}")
        } else {
            format!("{prefix}{page_title} - {app}")
        };
        if self.last_title.borrow().as_str() != title {
            self.window.set_title(&title);
            *self.last_title.borrow_mut() = title;
        }
    }

    fn close_tab(&mut self, id: TabId) -> Result<(), Box<dyn std::error::Error>> {
        if self.offer.as_ref().is_some_and(|o| o.tab == id) {
            self.offer = None;
        }
        let return_to = self
            .tabs
            .active()
            .filter(|t| t.id == id)
            .and_then(|t| t.content.opener);
        self.popups.borrow_mut().cancel_tab(id);
        self.permissions.borrow_mut().cancel_tab(id);
        if self.tabs.items.len() == 1 && self.tabs.active().is_some_and(|tab| tab.id == id) {
            self.open_tab(navigation::HOME.into())?;
        }
        if let Some(tab) = self.tabs.close(id) {
            let kept = kept_tab(&tab);
            // The page an engine starts on is no loss.
            let is_worth_reopening = match &kept {
                KeptTab::System(url) => url != navigation::HOME && navigation::address(url).is_ok(),
                KeptTab::Own(place) => *place != Place::test_page(test_pages::START),
            };
            if is_worth_reopening {
                self.closed.push(kept);
            }
            self.retire(tab.content);
        }
        if let Some(opener) = return_to {
            self.tabs.select(opener);
        }
        let activated = self.activate();
        #[cfg(test)]
        if let Err(error) = &activated {
            eprintln!(
                "Controlled tab-close activation failed: {error}; active lifecycle/native suspension: {:?}",
                self.tabs.active().map(|tab| (
                    tab.content.lifecycle.phase,
                    tab.content
                        .engine
                        .system()
                        .map(|engine| native_background::suspended(&engine.view))
                ))
            );
        }
        activated?;
        Ok(())
    }

    /// Opens the selected own-engine tab's find bar, or gives the keyboard back to it.
    fn open_find(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let own = self.tabs.active().and_then(|tab| tab.content.engine.own());
        let Some(is_asked) = own.and_then(crate::own_tab::OwnTab::open_find) else {
            return Err(crate::own_tab::NOTHING_TO_SEARCH.into());
        };
        // Only a field shown can take the keyboard.
        self.render();
        self.toolbar.focus()?;
        self.toolbar
            .evaluate_script(&format!("window.openFindBar&&openFindBar({is_asked})"))?;
        Ok(())
    }

    fn command(&mut self, command: Command) -> Result<(), Box<dyn std::error::Error>> {
        if self.clearing.is_some() {
            return Err("Data clearing is in progress; wait for its result.".into());
        }
        // Reading the library or the new-tab picture touches no website data, so
        // the new-tab page may ask while the engine is still being prepared.
        if !self.ready
            && !matches!(
                command,
                Command::Ready
                    | Command::ToolbarHeight(_)
                    | Command::Library(Action::Refresh)
                    | Command::RequestWallpaper
            )
        {
            return Err("Security initialization is not complete.".into());
        }
        match command {
            Command::FindInPage
            | Command::PrintPage
            | Command::ZoomIn
            | Command::ZoomOut
            | Command::ResetZoom => {
                let panel = self.effective_panel();
                if panel == Some(Panel::Instead) {
                    return Err(NEEDS_WEBSITE_PAGE.into());
                }
                if panel.is_some() {
                    return Err("Find, zoom and print apply to the visible website page. Return to the page first (F7).".into());
                }
                let tab = self.tabs.active().ok_or("No website tab is selected.")?;
                if let Some(own) = tab.content.engine.own() {
                    match command {
                        Command::ZoomIn => own.zoom_step(true)?,
                        Command::ZoomOut => own.zoom_step(false)?,
                        Command::ResetZoom => own.set_zoom(1.0)?,
                        Command::PrintPage => {
                            let page = own.goes_by_page().then(|| own.place_shown());
                            self.not_printed = page.map(|page| (tab.id, page));
                            self.inform(crate::own_tab::NO_PRINT.into());
                        }
                        _ => return self.open_find(),
                    }
                    self.render();
                    return Ok(());
                }
                let engine = tab.content.engine.system();
                let url = page_url(&tab.content.engine).unwrap_or_default();
                let Some(engine) = engine.filter(|_| navigation::allowed(&url)) else {
                    return Err(NEEDS_WEBSITE_PAGE.into());
                };
                match command {
                    Command::FindInPage => engine.find_in_page("", self.proxy.clone(), tab.id)
                        .map_err(|_| "Find in page could not open. Update WebView2 Runtime and try again.")?,
                    Command::PrintPage => engine.print_preview()
                        .map_err(|_| "Print preview could not open. Update WebView2 Runtime and try again.")?,
                    Command::ZoomIn => engine.zoom_step(true)?,
                    Command::ZoomOut => engine.zoom_step(false)?,
                    Command::ResetZoom => engine.view.zoom(1.0)?,
                    _ => unreachable!(),
                }
            }
            Command::MinimizeWindow => {
                self.window.set_minimized(true);
                return Ok(());
            }
            Command::ToggleMaximize => {
                if self.fullscreen.is_none() {
                    self.window.set_maximized(!self.window.is_maximized());
                }
                return Ok(());
            }
            Command::DragWindow => {
                if self.fullscreen.is_none() {
                    let _ = self.window.drag_window();
                }
                return Ok(());
            }
            Command::ResizeWindow(edge) => {
                if self.fullscreen.is_none() && !self.window.is_maximized() {
                    use winit::window::ResizeDirection;
                    let direction = match edge {
                        ui::ResizeEdge::North => ResizeDirection::North,
                        ui::ResizeEdge::NorthWest => ResizeDirection::NorthWest,
                        ui::ResizeEdge::NorthEast => ResizeDirection::NorthEast,
                    };
                    let _ = self.window.drag_resize_window(direction);
                }
                return Ok(());
            }
            Command::ShowWindowMenu { x, y } => {
                if x.is_finite() && y.is_finite() {
                    self.window
                        .show_window_menu(winit::dpi::LogicalPosition::new(x, y));
                }
                return Ok(());
            }
            Command::CloseWindow => return Ok(()),
            Command::RefreshDiagnostics => self.diagnostics.refresh()?,
            Command::OpenDefaultApps => self.open_default_apps(),
            Command::CopyText(text) => {
                // Only a selection of the address field, so bounded like an address.
                if text.chars().count() > navigation::MAX_ADDRESS {
                    return Err("The selection is too long to copy.".into());
                }
                crate::native_clipboard::write_text(&text)?;
            }
            Command::Suggest(text) => {
                // Typing goes on if the library is busy: that keystroke simply
                // gets no list. The answer goes to this window's toolbar.
                if text.len() <= rust_browser::suggestions::MAX_TEXT {
                    let _ = self.library.submit(library_worker::Job {
                        revision: 0,
                        action: Action::Suggest {
                            text,
                            window: u64::from(self.window.id()),
                        },
                        filter: Filter::default(),
                    });
                }
            }
            Command::PasteAddress => {
                let text = navigation::paste_text(&crate::native_clipboard::read_text()?);
                self.toolbar.evaluate_script(&format!(
                    "window.pasteAddress&&window.pasteAddress({})",
                    serde_json::to_string(&text)?
                ))?;
            }
            Command::DismissNotice => {
                if let Some((own, _)) = self.own_warning() {
                    own.dismiss_warning();
                }
                self.notice.clear();
            }
            Command::ClearDiagnostics { confirmed } => self.diagnostics.clear(confirmed)?,
            Command::ToolbarHeight(height) => {
                if !height.is_finite() || !(40.0..=320.0).contains(&height) {
                    return Err("Invalid toolbar size.".into());
                }
                self.chrome_height = height;
                self.resize()?;
            }
            Command::MoveTab { id, to } => {
                self.tabs.move_to(id, to);
                self.activate()?;
            }
            Command::MoveActive(backwards) => {
                if let Some(tab) = self.tabs.active() {
                    let id = tab.id;
                    let index = self.tabs.active_index();
                    let to = if backwards {
                        index.saturating_sub(1)
                    } else {
                        (index + 1).min(self.tabs.items.len() - 1)
                    };
                    self.tabs.move_to(id, to);
                    self.activate()?;
                }
            }
            Command::PinActive => {
                if let Some(tab) = self.tabs.active() {
                    let id = tab.id;
                    let pinned = !tab.pinned;
                    self.tabs.pin(id, pinned);
                    self.activate()?;
                }
            }
            Command::PinTab(id) => {
                let pinned = self
                    .tabs
                    .items
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| !t.pinned);
                if let Some(pinned) = pinned {
                    self.tabs.pin(id, pinned);
                    self.activate()?;
                }
            }
            Command::DuplicateTab(id) => {
                let Some(index) = self.tabs.items.iter().position(|t| t.id == id) else {
                    return Ok(());
                };
                let copied = kept_tab(&self.tabs.items[index]);
                self.panel = None;
                self.open_kept(copied)?;
                // `open_tab` appends and selects the copy; put it right after its source.
                if let Some(copy) = self.tabs.active().map(|t| t.id) {
                    self.tabs.move_to(copy, index + 1);
                }
                self.activate()?;
            }
            Command::CloseOtherTabs(id) => {
                // An unknown id would otherwise close every unpinned tab.
                if !self.tabs.items.iter().any(|t| t.id == id) {
                    return Ok(());
                }
                let others: Vec<TabId> = self
                    .tabs
                    .items
                    .iter()
                    .filter(|t| t.id != id && !t.pinned)
                    .map(|t| t.id)
                    .collect();
                self.panel = None;
                self.tabs.select(id);
                for other in others {
                    self.close_tab(other)?;
                }
                self.activate()?;
            }
            Command::KeepAwake => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.keep_awake = !tab.keep_awake;
                }
                self.activate()?;
            }
            Command::WakeTab => {
                if let Some(tab) = self.tabs.active_mut() {
                    let result = resume_page(&tab.content.engine);
                    tab.content.lifecycle.resumed(result.is_ok());
                    result?;
                }
            }
            Command::SetAutomaticSuspension(enabled) => {
                self.settings.automatic_suspension = enabled;
                if !enabled {
                    let window = &mut self.windows[self.current];
                    for tab in &mut window.tabs.items {
                        if matches!(
                            tab.content.lifecycle.phase,
                            Phase::Sleeping | Phase::Pending
                        ) {
                            let result = resume_page(&tab.content.engine);
                            tab.content.lifecycle.resumed(result.is_ok());
                            if result.is_err() {
                                window.notice="A sleeping tab could not resume. Select it and use Wake tab to retry.".into();
                            }
                        }
                    }
                }
            }
            Command::SetSuspendDelay(seconds) => {
                if !(15..=3600).contains(&seconds) {
                    return Err("Choose a suspension delay between 15 and 3600 seconds.".into());
                }
                self.settings.suspend_after_seconds = seconds;
            }
            Command::SetTheme(theme) => self.settings.theme = theme,
            Command::SetNewtabBackground(background) => {
                self.settings.newtab_background = background;
            }
            Command::ChooseWallpaper => {
                if self.private {
                    return Err("Choose a picture from a normal window; private windows do not change saved settings.".into());
                }
                let owner = match self.window.window_handle().map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => {
                        return Err(
                            "Could not identify the browser window for the file picker.".into()
                        );
                    }
                };
                let (proxy, profile) = (self.proxy.clone(), self.profile.clone());
                std::thread::Builder::new()
                    .name("wallpaper-picker".into())
                    .spawn(move || {
                        let result = native_downloads::choose_picture(owner).and_then(|chosen| {
                            chosen
                                .map(|path| rust_browser::wallpaper::choose(&profile, &path))
                                .transpose()
                        });
                        let _ = proxy.send_event(Event::WallpaperChosen(result));
                    })
                    .map_err(|_| "Could not open the file picker.")?;
            }
            Command::RequestWallpaper => {
                // Read off the UI thread: the picture can be several megabytes.
                let (proxy, profile, window) =
                    (self.proxy.clone(), self.profile.clone(), self.window.id());
                std::thread::Builder::new()
                    .name("wallpaper-load".into())
                    .spawn(move || {
                        let url = rust_browser::wallpaper::load(&profile);
                        let _ = proxy.send_event(Event::WallpaperLoaded(window, url));
                    })
                    .map_err(|_| "Could not read the new tab picture.")?;
            }
            Command::AnswerPasswordOffer { id, answer } => return self.answer_offer(id, answer),
            Command::FillLogin(username) => return self.fill_login(&username),
            Command::ListLogins { retry } => {
                if self.private {
                    return Err("Private windows never save passwords.".into());
                }
                if retry {
                    self.logins_failed = None;
                }
                self.send_logins(Some(self.window.id()));
                return Ok(());
            }
            Command::ShowLogin(login) => return self.show_login(&login),
            Command::DeleteLogin(login) => return self.delete_login(&login),
            // Contact details stay with WebView2's own autofill on Windows.
            Command::FillContact => return Err("WebView2 fills contact details itself.".into()),
            Command::SetSiteBlocking(on) => {
                return Err(format!(
                    "Use the extension's own panel to turn blocking {} for a site.",
                    if on { "on" } else { "off" }
                )
                .into());
            }
            Command::SetBuiltInBlocker(on) => self.set_built_in_blocker(on)?,
            Command::UpdateBuiltInBlocker => {
                return Err("uBlock Origin updates its own filter lists.".into());
            }
            Command::SetCountBlocked(on) => {
                if self.private {
                    return Err("Private windows never count blocked requests.".into());
                }
                self.settings.count_blocked = on;
                if on {
                    self.count_blocked_everywhere();
                } else {
                    self.stop_counting_everywhere();
                }
            }
            Command::SetVerticalTabs(on) => {
                if self.private {
                    return Err(
                        "Private windows follow this setting from normal windows; change it there."
                            .into(),
                    );
                }
                self.settings.vertical_tabs = on;
                // Every open window of this process follows the setting at once.
                let current = self.current;
                let mut result = Ok(());
                for index in 0..self.windows.len() {
                    self.current = index;
                    if let Err(error) = self.sync_vertical_tabs() {
                        result = Err(error);
                    }
                }
                // Focus stays on the switch the user just used.
                self.current = current;
                result?;
            }
            Command::SetBookmarksBar(on) => {
                if self.private {
                    return Err(
                        "Private windows have no bookmarks bar; normal bookmarks stay separate."
                            .into(),
                    );
                }
                self.settings.bookmarks_bar = on;
            }
            Command::OpenBookmarkFolder(id) => {
                if self.private {
                    return Err("Bookmarks are unavailable in private windows.".into());
                }
                if !self.library_data.folders.iter().any(|f| f.id == id) {
                    return Err("That bookmark folder no longer exists.".into());
                }
                self.menu_folder = Some(id);
                self.library_action(Action::Refresh)?;
            }
            Command::SetShowRecent(value) => {
                if self.private && value {
                    return Err("Private windows do not show normal browsing history.".into());
                }
                self.settings.show_recent = value;
                self.library_action(Action::Refresh)?;
            }
            Command::AddFavorite { title, url } => {
                let mut settings = self.settings.clone();
                let url = navigation::address(&url)?;
                // An open tab on the same site lends its icon at once.
                let icon = self
                    .windows
                    .iter()
                    .flat_map(|w| &w.tabs.items)
                    .find(|t| {
                        rust_browser::settings::same_site(&t.url, &url)
                            && rust_browser::settings::valid_icon(&t.content.state.favicon)
                    })
                    .map(|t| t.content.state.favicon.clone())
                    .unwrap_or_default();
                settings.favorites.push(rust_browser::settings::Favorite {
                    title: title.trim().into(),
                    url,
                    icon,
                });
                settings.validate()?;
                self.settings = settings;
            }
            Command::RemoveFavorite(index) => {
                if index >= self.settings.favorites.len() {
                    return Err("Favorite no longer exists.".into());
                }
                self.settings.favorites.remove(index);
            }
            // Need the event loop; handled by App before commands reach here.
            Command::NewWindow
            | Command::OpenSavedWindow(_)
            | Command::ReopenClosedWindow
            | Command::ExitBrowser => {}
            Command::NewPrivateWindow => open_profile(&self.profile_id, true)?,
            Command::RefreshProfiles => self.refresh_profiles(),
            Command::OpenProfile(id) => {
                self.refresh_profiles();
                if self.profiles.get(&id).is_none() {
                    return Err("That profile no longer exists.".into());
                }
                open_profile(&id, false)?;
            }
            Command::AddProfile { name, color } => {
                let profile = self.change_profiles(|r| {
                    let name = name.unwrap_or_else(|| r.suggested_name());
                    let color = color.unwrap_or_else(|| r.suggested_color().into());
                    r.create(&name, &color)
                })?;
                open_profile(&profile.id, false)?;
                self.inform(format!("Opening the new profile {}.", profile.name));
            }
            Command::EditProfile { id, name, color } => {
                self.change_profiles(|r| r.edit(&id, &name, &color))?;
            }
            Command::DeleteProfile(id) => {
                if id == self.profile_id {
                    return Err("Switch to another profile to delete this one.".into());
                }
                if self.private {
                    return Err("Manage profiles from a normal window.".into());
                }
                let name = self
                    .profiles
                    .get(&id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                let trash = rust_browser::profiles::delete(&self.profiles_root, &id);
                self.refresh_profiles();
                if let Some(trash) = trash? {
                    // Its WebView2 data can be large; remove it off the UI thread.
                    let _ = std::thread::Builder::new()
                        .name("profile-delete".into())
                        .spawn(move || std::fs::remove_dir_all(trash));
                }
                self.inform(format!("Deleted the profile {name} and its data."));
            }
            Command::OpenExtensionPopup { id, right, top } => {
                self.open_extension_popup(id, right, top);
            }
            Command::FindText { text, tab, .. } => {
                if text.chars().count() > ui::MOST_FIND_LETTERS {
                    return Err("Find takes at most 1000 characters.".into());
                }
                let searched = self.tabs.items.iter().find(|open| Some(open.id) == tab);
                if let Some(own) = searched.and_then(|tab| tab.content.engine.own()) {
                    own.look_for(text);
                }
                return Ok(());
            }
            Command::FindNext(forward) => {
                let searches = self
                    .find_bar()
                    .is_some_and(|(_, own)| own.find_next(forward));
                let is_own = |tab: &Tab<Page>| tab.content.engine.own().is_some();
                if !searches && self.tabs.active().is_some_and(is_own) {
                    return self.command(Command::FindInPage);
                }
                return Ok(());
            }
            Command::CloseFind => {
                if self.find_bar().is_some_and(|(_, own)| own.close_find()) {
                    self.focus_active()?;
                }
                return Ok(());
            }
            Command::Escape => {
                if self.find_bar().is_none() {
                    return self.command(Command::Stop);
                }
                // An open dropdown closes first, which its page does by itself.
                if !self.menu_open {
                    return self.command(Command::CloseFind);
                }
                return Ok(());
            }
            Command::SetFindArea {
                x,
                y,
                width,
                height,
                radius,
            } => {
                let area = clip_area([x, y, width, height], radius);
                let shown = &self.windows[self.current].find_area;
                if area.is_some() && self.find_bar().is_some() && shown.replace(area) != area {
                    self.resize()?;
                }
                return Ok(());
            }
            Command::SetMenuOpen(open) => {
                // A dropdown and an extension popup are never open together.
                if open {
                    self.close_extension_popup(false);
                }
                if !open {
                    self.menu_folder = None;
                    self.menu_area = None;
                }
                if open != self.menu_open {
                    self.menu_open = open;
                    self.menu_opened_at = open.then(Instant::now);
                    self.activate()?;
                }
            }
            Command::SetMenuArea {
                x,
                y,
                width,
                height,
                radius,
            } => {
                let area = clip_area([x, y, width, height], radius);
                if !self.menu_open || area.is_none() {
                    return Ok(());
                }
                if self.menu_area != area {
                    self.menu_area = area;
                    self.resize()?;
                }
            }
            Command::AddExtension => {
                if self.private {
                    return Err("Add extensions from a normal window; private windows never run extensions.".into());
                }
                if self
                    .settings
                    .extensions
                    .iter()
                    .filter(|e| !e.built_in)
                    .count()
                    >= rust_browser::settings::MAX_EXTENSIONS
                {
                    return Err(format!(
                        "At most {} extensions can be added. Remove one first.",
                        rust_browser::settings::MAX_EXTENSIONS
                    )
                    .into());
                }
                let owner = match self.window.window_handle().map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => {
                        return Err(
                            "Could not identify the browser window for the folder picker.".into(),
                        );
                    }
                };
                let proxy = self.proxy.clone();
                std::thread::Builder::new()
                    .name("extension-folder-picker".into())
                    .spawn(move || {
                        let result = native_downloads::choose_extension_folder(owner);
                        let _ = proxy
                            .send_event(Event::Extension(native_extensions::Reply::Folder(result)));
                    })
                    .map_err(|_| "Could not open the folder picker.")?;
            }
            Command::SetExtensionEnabled { id, enabled } => {
                if self.private
                    || !native_extensions::valid_id(&id)
                    || !self.settings.extensions.iter().any(|e| e.id == id)
                {
                    return Err("That extension is not one you added.".into());
                }
                let engine = self.active_system().ok_or(NO_SYSTEM_TAB)?;
                native_extensions::set_enabled(&engine.view, id, enabled, self.proxy.clone())?;
            }
            Command::RemoveExtension(id) => {
                if self.private
                    || !native_extensions::valid_id(&id)
                    || !self.settings.extensions.iter().any(|e| e.id == id)
                {
                    return Err("That extension is not one you added.".into());
                }
                let engine = self.active_system().ok_or(NO_SYSTEM_TAB)?;
                native_extensions::remove(&engine.view, id, self.proxy.clone())?;
            }
            Command::ImportBookmarks => {
                if self.private {
                    return Err("Import bookmarks from a normal window; private windows do not write bookmarks.".into());
                }
                let owner = match self.window.window_handle().map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => {
                        return Err(
                            "Could not identify the browser window for the file picker.".into()
                        );
                    }
                };
                let proxy = self.proxy.clone();
                std::thread::Builder::new()
                    .name("bookmark-file-picker".into())
                    .spawn(move || {
                        let result = native_downloads::choose_bookmarks_file(owner);
                        let _ = proxy.send_event(Event::BookmarkFile(result));
                    })
                    .map_err(|_| "Could not open the file picker.")?;
            }
            Command::ImportPasswords => {
                if self.private {
                    return Err("Import passwords from a normal window; private windows never save passwords.".into());
                }
                let owner = match self.window.window_handle().map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => {
                        return Err(
                            "Could not identify the browser window for the file picker.".into()
                        );
                    }
                };
                #[cfg(test)]
                let picked = self.picked_passwords.take();
                #[cfg(not(test))]
                let picked: Option<PathBuf> = None;
                let (proxy, window) = (self.proxy.clone(), self.window.id());
                std::thread::Builder::new()
                    .name("password-file-picker".into())
                    .spawn(move || {
                        let chosen = match picked {
                            Some(path) => Ok(Some(path)),
                            None => native_downloads::choose_passwords_file(owner),
                        };
                        let read = chosen.and_then(|path| {
                            path.map(|path| {
                                rust_browser::password_import::read_file(&path)
                                    .map_err(|error| error.message())
                            })
                            .transpose()
                        });
                        let _ = proxy.send_event(Event::PasswordFile(window, read));
                    })
                    .map_err(|_| "Could not open the file picker.")?;
            }
            Command::SetSavePasswords(value) => {
                if self.private {
                    return Err("Private windows never save passwords.".into());
                }
                self.settings.save_passwords = value;
                // Switched on now, so passwords are Rust Browser's own already.
                self.settings.own_logins_explained = true;
                if !value {
                    self.offer = None;
                }
            }
            Command::SetAutofill(value) => {
                if self.private {
                    return Err("Private windows never fill in forms.".into());
                }
                self.settings.autofill = value;
                self.apply_forms_everywhere()?;
            }
            Command::SetRestoreSession(value) => {
                if self.private {
                    return Err("Private windows never retain sessions.".into());
                }
                self.settings.restore_session = value;
                if !value {
                    if let Some(store) = &self.store {
                        store.forget_session(self.settings.clone())?;
                    }
                    privacy::clear_session_backups(&self.profile)?;
                }
            }
            Command::ClearData(request) => self.begin_clear(request, None)?,
            Command::RevokePermission {
                origin,
                capability,
                confirmed,
            } => {
                if !confirmed
                    || security::permission_origin(&origin).as_deref() != Some(origin.as_str())
                {
                    return Err("Invalid or unconfirmed permission revocation.".into());
                }
                self.begin_clear(
                    ClearRequest {
                        permissions: true,
                        confirmed: true,
                        ..ClearRequest::default()
                    },
                    Some((origin, capability)),
                )?;
            }
            Command::PermissionDecision {
                id,
                decision,
                remember,
            } => {
                let prompt = self.permissions.borrow().prompt();
                if let Some(prompt) = prompt.filter(|p| p.id == id) {
                    let current = self
                        .tabs
                        .active()
                        .and_then(|tab| page_url(&tab.content.engine))
                        .and_then(|url| security::origin(&url));
                    if current.as_deref() != Some(prompt.origin.as_str()) {
                        self.permissions.borrow_mut().resolve(id, Decision::Deny)?;
                        return Err("Permission request expired after navigation.".into());
                    }
                    if remember {
                        self.library_action(Action::SetPermission {
                            origin: prompt.origin,
                            capability: prompt.capability,
                            decision: Some(decision),
                        })?;
                    }
                    self.permissions.borrow_mut().resolve(id, decision)?;
                    // The answer was given over the page; stay on it.
                    self.activate()?;
                }
            }
            Command::ShowPanel(panel) => {
                if panel == Panel::NewTab {
                    return self.command(Command::Home);
                }
                // Bookmarks, history and downloads open beside the page; Privacy &
                // security stays a full panel.
                if matches!(panel, Panel::Bookmarks | Panel::History | Panel::Downloads) {
                    return self.open_library(panel);
                }
                self.panel = Some(panel);
                self.filter = Filter::default();
                self.activate()?;
                self.library_action(Action::Refresh)?;
            }
            Command::CloseLibrary => {
                self.windows[self.current].library_panel = None;
                self.activate()?;
            }
            Command::ToggleLibrary => {
                if self.windows[self.current].library_panel.is_some() {
                    self.windows[self.current].library_panel = None;
                    self.activate()?;
                } else {
                    return self.open_library(Panel::Bookmarks);
                }
            }
            Command::SetLibraryWidth(width) => {
                if !width.is_finite() {
                    return Err("Invalid library width.".into());
                }
                self.library_width = width.clamp(LIBRARY_MIN, LIBRARY_MAX);
                self.resize()?;
            }
            Command::ClosePanel => {
                self.panel = None;
                self.activate()?;
            }
            Command::QueryLibrary(filter) => {
                self.filter = filter;
                self.library_action(Action::Refresh)?;
            }
            Command::Library(action) => {
                if matches!(&action,Action::RemoveFolder{id} if self.filter.folder==Some(*id)) {
                    self.filter.folder = None;
                }
                let saved_url = match &action {
                    Action::SaveBookmark { url, .. } => Some(url.clone()),
                    _ => None,
                };
                self.library_action(action)?;
                if let Some(url) = saved_url
                    && let Some(icon) = self.site_icon_from_tabs(&url)
                {
                    let _ = self.library_action(Action::UpdateBookmarkIcon { url, icon });
                }
            }
            Command::BookmarkCurrent => {
                if self.private {
                    return Err("Bookmarks are unavailable in private windows; normal bookmarks remain unchanged.".into());
                }
                if let Some(tab) = self.tabs.active() {
                    let url = tab.url.clone();
                    let title = if tab.title == "New tab" {
                        url.clone()
                    } else {
                        tab.title.clone()
                    };
                    let action = Action::SaveBookmark {
                        id: None,
                        title,
                        url: url.clone(),
                        folder: None,
                    };
                    self.library_action(action)?;
                    if let Some(icon) = self.site_icon_from_tabs(&url) {
                        let _ = self.library_action(Action::UpdateBookmarkIcon { url, icon });
                    }
                    // The star's dropdown edits or removes it; the reply names it.
                    self.toolbar
                        .evaluate_script("window.openStar&&window.openStar()")?;
                }
            }
            Command::OpenSaved { url, new_tab } => {
                let url = rust_browser::library::bookmark_url(&url).map_err(|e| e.to_string())?;
                self.panel = None;
                // A bookmark or history entry never opens in the own engine by itself.
                let own = self.tabs.active().and_then(|tab| tab.content.engine.own());
                if new_tab || own.is_some() {
                    self.open_tab(url)?;
                    self.activate()?;
                } else {
                    self.activate()?;
                    self.command(Command::Navigate(url))?;
                }
            }
            Command::OpenSavedTabs(urls) => {
                if urls.is_empty() || urls.len() > rust_browser::library::MAX_MENU_LINKS {
                    return Err("There are no bookmarks to open.".into());
                }
                let urls = urls
                    .iter()
                    .map(|url| rust_browser::library::bookmark_url(url))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                self.panel = None;
                let mut first = None;
                let mut failed = None;
                for url in urls {
                    match self.open_tab(url) {
                        Ok(()) => first = first.or_else(|| self.tabs.active().map(|t| t.id)),
                        // The tab limit: keep what opened and say why the rest did not.
                        Err(error) => {
                            failed = Some(error.to_string());
                            break;
                        }
                    }
                }
                if let Some(id) = first {
                    self.tabs.select(id);
                }
                self.activate()?;
                if let Some(error) = failed {
                    return Err(error.into());
                }
            }
            Command::OpenSavedPrivate(url) => {
                let url = rust_browser::library::bookmark_url(&url).map_err(|e| e.to_string())?;
                open_profile_at(&self.profile_id, true, Some(&url))?;
            }
            Command::SetHistoryEnabled(value) => {
                self.settings.history_enabled = value;
            }
            Command::CancelDownload(id) => {
                self.downloads.borrow_mut().cancel(id)?;
            }
            Command::OpenDownloadFolder(id) => {
                if let Some(folder) = self.downloads.borrow().folder(id) {
                    native_downloads::open_folder(&folder)?;
                }
            }
            Command::NewTab => {
                self.panel = None;
                self.open_tab(navigation::HOME.into())?;
                self.activate()?;
                self.command(Command::FocusAddress)?;
                if self.settings.show_recent && !self.private {
                    self.library_action(Action::Refresh)?;
                }
            }
            Command::SelectTab(id) => {
                self.panel = None;
                if self.tabs.select(id) {
                    self.activate()?;
                }
            }
            Command::CycleTab(backwards) => {
                self.panel = None;
                self.tabs.cycle(backwards);
                self.activate()?;
            }
            Command::SelectIndex(index) => {
                self.panel = None;
                let last = self.tabs.items.len().saturating_sub(1);
                if let Some(tab) = self.tabs.items.get(index.min(last)) {
                    let id = tab.id;
                    self.tabs.select(id);
                    self.activate()?;
                }
            }
            Command::ReopenClosedTab => {
                // A tab that the own engine cannot open now stays for later and does not
                // keep the ones closed before it from coming back.
                let mut passed = Vec::new();
                let mut failure = None;
                let mut reopened = false;
                while let Some(tab) = self.closed.pop() {
                    let Err(error) = self.open_kept(tab.clone()) else {
                        reopened = true;
                        break;
                    };
                    failure.get_or_insert(error);
                    let is_own = matches!(tab, KeptTab::Own(_));
                    passed.push(tab);
                    if !is_own {
                        break;
                    }
                }
                for tab in passed.into_iter().rev() {
                    self.closed.push(tab);
                }
                if !reopened {
                    let Some(error) = failure else {
                        self.inform("No recently closed tab to reopen in this window.".into());
                        return Ok(());
                    };
                    self.panel = None;
                    return Err(error);
                }
                self.panel = None;
                self.activate()?;
            }
            Command::CloseTab(id) => self.close_tab(id)?,
            Command::CloseActive => {
                if let Some(tab) = self.tabs.active() {
                    self.close_tab(tab.id)?;
                }
            }
            Command::SetSearchEngine(engine) => {
                self.settings.search_engine = engine;
            }
            Command::SetOwnEngine(on) => {
                if !test_pages::AVAILABLE {
                    return Err("This build has no own engine.".into());
                }
                if self.private {
                    return Err("Change this setting in a normal window.".into());
                }
                // Own-engine tabs already open stay until they are closed; the
                // next start leaves them out while the switch is off.
                self.settings.own_engine = on;
                self.own_engine_offered.set(self.own_engine_on());
            }
            Command::NewOwnEngineTab => {
                self.panel = None;
                self.open_own_tab(Place::test_page(test_pages::START))?;
                self.activate()?;
                self.command(Command::FocusAddress)?;
            }
            Command::OpenInSystemEngine => {
                let search = self.settings.search_engine;
                let own = self.tabs.active().and_then(|tab| tab.content.engine.own());
                if let Some(own) = own.filter(|own| own.way_to_system_engine().is_some()) {
                    let place = own.place_shown();
                    self.open_in_system_engine(place.in_system_engine(search)?)?;
                }
            }
            // Only what the notice shown offers, by the rules for a link of the page.
            Command::FollowForward => {
                let Some(place) = self.own_warning().and_then(|(own, _)| own.way_forward()) else {
                    return Ok(());
                };
                self.go_in_own_engine(|own| own.follow(place))?;
            }
            // Asked again, as the tab may have gone on since its menu opened.
            Command::OpenInOtherEngine(id) => {
                let search = self.settings.search_engine;
                let tab = self.tabs.items.iter().find(|tab| tab.id == id);
                match tab.and_then(|tab| self.elsewhere(tab)) {
                    Some((OtherEngine::Own, place)) => self.open_in_own_engine(place)?,
                    Some((OtherEngine::System, place)) => {
                        self.open_in_system_engine(place.in_system_engine(search)?)?;
                    }
                    None => {}
                }
            }
            Command::PageMenu(item) => {
                let menu = self.page_menu_now().cloned();
                self.page_menu = None;
                let Some(menu) = menu else {
                    return Ok(());
                };
                match item {
                    ui::PageMenuItem::OpenLink => {
                        self.open_own_tab_beside(menu.link()?, Opens::Behind)?;
                    }
                    ui::PageMenuItem::CopyLink => {
                        if let Some(address) = menu.link_to_copy() {
                            crate::native_clipboard::write_text(address)?;
                        }
                    }
                    ui::PageMenuItem::CopyText => {
                        if let Some(own) = self.tabs.active().and_then(|t| t.content.engine.own()) {
                            own.copy();
                        }
                    }
                    ui::PageMenuItem::SelectAll => {
                        if let Some(own) = self.tabs.active().and_then(|t| t.content.engine.own()) {
                            own.select_all();
                        }
                    }
                    ui::PageMenuItem::OpenInSystemEngine => {
                        self.open_in_system_engine(menu.in_system_engine()?)?;
                    }
                }
            }
            // The prompt answers for the selected tab, which it was shown for.
            Command::WaitForPage => {
                if let Some(own) = self.tabs.active().and_then(|t| t.content.engine.own()) {
                    own.wait();
                }
            }
            Command::ClosePage => {
                let Some(tab) = self.tabs.active() else {
                    return Ok(());
                };
                let id = tab.id;
                if let Some(own) = tab.content.engine.own()
                    && own.hung()
                {
                    own.close_hung();
                    // Shows the stopped page and records its code now.
                    self.own_page(id);
                }
            }
            // A tab keeps its engine: what is typed in an own-engine tab opens
            // there or is refused there.
            Command::Navigate(input)
                if self
                    .tabs
                    .active()
                    .is_some_and(|tab| tab.content.engine.own().is_some()) =>
            {
                let place = Place::typed(&input)?;
                self.notice.clear();
                self.go_in_own_engine(|own| own.open(place))?;
            }
            Command::Home
                if self
                    .tabs
                    .active()
                    .is_some_and(|tab| tab.content.engine.own().is_some()) =>
            {
                return self.command(Command::NewTab);
            }
            Command::Navigate(input) => {
                let panel_open = self.effective_panel().is_some();
                let focused = self.is_focused();
                self.permissions.borrow_mut().cancel_all();
                let url = navigation::resolve(&input, self.settings.search_engine)?;
                self.notice.clear();
                self.panel = None;
                if let Some(tab) = self.tabs.active_mut() {
                    tab.content.engine.load(&LoadTarget::web(&url)?)?;
                    tab.content.leaving_for_home = false;
                    tab.content.stands_for = None;
                    tab.url = url.clone();
                    tab.content.state.url = url;
                    tab.content.state.message = "Connecting…".into();
                    tab.content.state.loading = true;
                    tab.content.state.failed = false;
                }
                // Focusing a page of a background window would pull it forward.
                if focused && let Some(tab) = self.tabs.active() {
                    tab.content.engine.focus()?;
                }
                if panel_open {
                    self.activate()?;
                }
            }
            Command::Home => {
                self.panel = None;
                self.permissions.borrow_mut().cancel_all();
                if let Some(tab) = self.tabs.active_mut() {
                    let result = resume_page(&tab.content.engine);
                    tab.content.lifecycle.resumed(result.is_ok());
                    result?;
                    tab.url = navigation::HOME.into();
                    tab.title = "New tab".into();
                    tab.content.state.url = tab.url.clone();
                    tab.content.state.failed = false;
                    tab.content.engine.load(&LoadTarget::Blank)?;
                    tab.content.leaving_for_home = true;
                    tab.content.stands_for = None;
                }
                self.activate()?;
                if self.settings.show_recent && !self.private {
                    self.library_action(Action::Refresh)?;
                }
            }
            Command::Ready => {
                self.last_render.borrow_mut().clear();
                self.find_shown.set(None);
                let window = &self.windows[self.current];
                for side in [&window.tabs_view, &window.library_view]
                    .into_iter()
                    .flatten()
                {
                    side.last_render.borrow_mut().clear();
                }
                self.activate()?;
            }
            Command::FocusAddress => {
                self.toolbar.focus()?;
                self.toolbar.evaluate_script("window.focusAddress()")?;
            }
            Command::FocusTabs => {
                let column = self.windows[self.current]
                    .tabs_view
                    .as_ref()
                    .filter(|_| self.current_layout().tabs.is_some())
                    .map(|side| &side.view);
                let view = column.unwrap_or(&self.toolbar);
                view.focus()?;
                view.evaluate_script("window.focusActiveTab && window.focusActiveTab()")?;
            }
            Command::FocusPage => {
                self.panel = None;
                self.activate()?;
                let focus = match self.effective_panel() {
                    Some(Panel::NewTab) => Some("document.getElementById('home-query').focus()"),
                    Some(Panel::Instead) => Some("window.focusInstead()"),
                    _ => None,
                };
                if let Some(focus) = focus {
                    // Only a field shown can take the keyboard.
                    self.render();
                    self.toolbar.evaluate_script(focus)?;
                } else if let Some(tab) = self.tabs.active() {
                    tab.content.engine.focus()?;
                }
            }
            other => {
                let panel = self.effective_panel();
                if let Some(tab) = self.tabs.active_mut() {
                    if matches!(other, Command::Back) && !tab.content.state.back
                        || matches!(other, Command::Forward) && !tab.content.state.forward
                    {
                        return Ok(());
                    }
                    let action = match other {
                        Command::Back => NavigationCommand::Back,
                        Command::Forward => NavigationCommand::Forward,
                        Command::Reload => NavigationCommand::Reload,
                        Command::Stop => NavigationCommand::Stop,
                        _ => return Ok(()),
                    };
                    tab.content.engine.navigate(action)?;
                    tab.content.leaving_for_home = false;
                    if tab.content.engine.own().is_some() {
                        follow_own_page(tab);
                        // What was said about the page before goes with it.
                        if !matches!(other, Command::Stop) {
                            self.notice.clear();
                        }
                    } else if matches!(other, Command::Stop) {
                        tab.content.state.loading = false;
                        tab.content.state.message = "Stopped.".into();
                    }
                }
                // A stopped page started again gets its page area back.
                if self.effective_panel() != panel {
                    self.activate()?;
                }
            }
        }
        self.persist();
        Ok(())
    }

    /// Adds a page that tab `id` has shown to the browser history, if that is kept.
    /// `number` tells the visits of one tab apart.
    fn record_visit(
        &self,
        id: TabId,
        number: u64,
        url: String,
        title: String,
    ) -> Result<(), &'static str> {
        if !self.settings.history_enabled || self.private || self.clearing.is_some() {
            return Ok(());
        }
        self.library.submit(library_worker::Job {
            revision: 0,
            action: Action::Record {
                key: format!("{}-{id}-{number}", self.run_id),
                url,
                title,
                timestamp: rust_browser::library::now(),
            },
            filter: Filter::default(),
        })
    }

    fn page_event(&mut self, id: TabId, event: PageEvent) {
        let completed = matches!(&event, PageEvent::Completed { error: None, .. });
        let was_local = self
            .tabs
            .active()
            .is_some_and(|tab| tab.url == navigation::HOME);
        let current = self.current;
        let mut visit = None;
        let mut icon_seen = None;
        let Some(tab) = self.windows[current].tabs.get_mut(id) else {
            return;
        };
        match event {
            PageEvent::Loading => {
                // Keep critical-operation protection until the document is closed: a POST
                // navigation can still be uploading while NavigationStarting fires.
                tab.content.lifecycle.resumed(true);
                tab.content.lifecycle.visible(true, self.started.elapsed());
                tab.content.lifecycle.visible(
                    self.permissions.borrow().active == Some(id),
                    self.started.elapsed(),
                );
                self.permissions.borrow_mut().cancel_tab(id);
                tab.content.state.loading = true;
                tab.content.state.failed = false;
                tab.content.state.message = "Loading…".into();
                // A new document: its helper reports its own forms.
                tab.content.forms = Forms::default();
            }
            PageEvent::Cancelled => {
                if tab.content.state.loading {
                    tab.content.state.loading = false;
                    tab.content.state.failed = false;
                    tab.content.state.message =
                        "Navigation cancelled. The previous page is kept when available.".into();
                }
            }
            PageEvent::Changed => {}
            PageEvent::Favicon(data) => {
                icon_seen = Some((tab.url.clone(), data.clone()));
                tab.content.state.favicon = data;
            }
            PageEvent::Title(title) => {
                tab.title = if tab.url == navigation::HOME {
                    "New tab".into()
                } else {
                    shown_title(&title, 120)
                }
            }
            PageEvent::Completed {
                error,
                http_status,
                navigation_id,
                url,
                title,
            } => {
                if error.is_some() && self.unrecorded_failures.len() < MAX_TABS {
                    self.unrecorded_failures
                        .push((Instant::now() + FAILURE_RECORD_DELAY, id));
                }
                if error.is_none() && http_status.is_none() {
                    visit = Some((navigation_id, url, title));
                }
                tab.content.state.loading = false;
                tab.content.state.failed = error.is_some();
                tab.content.state.message = match (error, http_status) {
                    (Some(error), _) => format!("Error: {error}"),
                    (None, Some(code)) => http_status_message(code),
                    // Only the message; the shortcut hints are in the address field's
                    // tooltip and Menu > Keyboard shortcuts.
                    (None, None) => "Ready".into(),
                };
            }
            PageEvent::Error(error) => {
                self.diagnostics.record(DiagnosticCode::NavigationFailed);
                tab.content.state.loading = false;
                tab.content.state.failed = true;
                tab.content.state.message = format!("Error: {error}");
            }
        }
        let view_url = page_url(&tab.content.engine);
        if let Some(url) = adopted_address(view_url.as_deref(), &mut tab.content.leaving_for_home) {
            tab.url = url.clone();
            tab.content.state.url = url;
            tab.content.stands_for = None;
        }
        (tab.content.state.back, tab.content.state.forward) = tab.content.engine.history();
        if completed
            && returned_to_new_tab(
                &tab.url,
                page_url(&tab.content.engine).as_deref(),
                tab.content.state.forward,
            )
        {
            tab.url = navigation::HOME.into();
            tab.content.state.url = navigation::HOME.into();
            tab.title = "New tab".into();
            tab.content.state.favicon.clear();
        }
        if let Some((number, url, title)) = visit
            && let Err(message) = self.record_visit(id, number, url, title)
        {
            self.notice = message.into();
        }
        let is_local = self
            .tabs
            .active()
            .is_some_and(|tab| tab.url == navigation::HOME);
        if was_local != is_local {
            let _ = self.activate();
        }
        // Favourites and bookmarks on this site keep the icon. An icon too large
        // to keep in `session.json` still fits in SQLite bookmarks (`MAX_BOOKMARK_ICON`).
        if let Some((url, icon)) = icon_seen {
            if rust_browser::settings::valid_icon(&icon) {
                // The favourite's own page always updates its icon. Another page of
                // the same site only fills a missing one: pages without an icon of
                // their own get the engine's generic icon, which must not replace it.
                for favorite in &mut self.settings.favorites {
                    let exact = favorite.url == url;
                    if exact
                        || (favorite.icon.is_empty()
                            && rust_browser::settings::same_site(&favorite.url, &url))
                    {
                        favorite.icon.clone_from(&icon);
                    }
                }
            }
            if !self.private
                && self.clearing.is_none()
                && rust_browser::library::valid_bookmark_icon(&icon)
                && self.should_update_bookmark_icon(&url, &icon)
            {
                let _ = self.library_action(Action::UpdateBookmarkIcon { url, icon });
            }
        }
        self.persist();
        self.start_engine_clear();
    }

    fn site_icon_from_tabs(&self, url: &str) -> Option<String> {
        let Ok(normalized) = rust_browser::library::bookmark_url(url) else {
            return None;
        };
        let exact = self
            .windows
            .iter()
            .flat_map(|w| &w.tabs.items)
            .find(|t| {
                t.url == normalized
                    && rust_browser::library::valid_bookmark_icon(&t.content.state.favicon)
            })
            .map(|t| t.content.state.favicon.clone());
        if exact.is_some() {
            return exact;
        }
        self.windows
            .iter()
            .flat_map(|w| &w.tabs.items)
            .find(|t| {
                rust_browser::settings::same_site(&t.url, &normalized)
                    && rust_browser::library::valid_bookmark_icon(&t.content.state.favicon)
            })
            .map(|t| t.content.state.favicon.clone())
    }

    fn should_update_bookmark_icon(&self, url: &str, icon: &str) -> bool {
        if self.library_data.bookmarks.len() >= 200 {
            return true;
        }
        let matches_entry = |saved_url: &str, saved_icon: &str| {
            (saved_url == url && saved_icon != icon)
                || (saved_icon.is_empty() && rust_browser::settings::same_site(saved_url, url))
        };
        self.library_data
            .page_bookmark
            .as_ref()
            .is_some_and(|b| matches_entry(&b.url, &b.icon))
            || self
                .library_data
                .bookmarks
                .iter()
                .any(|b| matches_entry(&b.url, &b.icon))
            || self.library_data.bar.iter().any(|item| match item {
                rust_browser::library::BarItem::Link {
                    url: u, icon: ic, ..
                } => matches_entry(u, ic),
                _ => false,
            })
    }

    fn library_action(&mut self, action: Action) -> Result<(), Box<dyn std::error::Error>> {
        if self.private
            && matches!(
                action,
                Action::SaveBookmark { .. }
                    | Action::ImportBookmarks(_)
                    | Action::UpdateBookmarkIcon { .. }
                    | Action::RemoveBookmark { .. }
                    | Action::SaveFolder { .. }
                    | Action::RemoveFolder { .. }
                    | Action::Record { .. }
            )
        {
            return Err("Private windows do not write bookmarks or history.".into());
        }
        self.revision += 1;
        let mut filter = self.filter.clone();
        filter.menu_folder = self.menu_folder;
        filter.page = self
            .tabs
            .active()
            .filter(|tab| navigation::allowed(&tab.url))
            .map(|tab| tab.url.clone());
        self.library.submit(library_worker::Job {
            revision: self.revision,
            action,
            filter,
        })?;
        Ok(())
    }

    fn suspension_protection(&self, id: TabId, audio: bool) -> Protection {
        let tab = self.tabs.items.iter().find(|tab| tab.id == id);
        Protection {
            active: self.tabs.active().is_some_and(|tab| tab.id == id),
            pinned: tab.is_some_and(|t| t.pinned),
            keep_awake: tab.is_some_and(|t| t.keep_awake),
            loading: tab.is_none_or(|t| t.content.state.loading),
            downloads: self.downloads.borrow().active_count() > 0,
            permissions: self.permissions.borrow().prompt().is_some(),
            capture: self.permissions.borrow().protected(id)
                || tab.is_some_and(|t| {
                    page_activity(&t.content.engine).is_some_and(|a| {
                        a.protected.get() || !a.observable.get() || a.fullscreen.get()
                    }) || t.content.opener.is_some()
                })
                || self.tabs.items.iter().any(|t| t.content.opener == Some(id)),
            audio,
            busy: !self.ready || self.clearing.is_some() || self.popups.borrow().busy(),
        }
    }
    fn background_tick(&mut self) -> bool {
        if Instant::now() < self.next_background {
            return false;
        }
        let gap = self.last_background.elapsed() > Duration::from_secs(30);
        self.last_background = Instant::now();
        self.next_background = Instant::now() + Duration::from_secs(1);
        if gap {
            let started = self.started;
            for window in &mut self.windows {
                let active = window.tabs.active().map(|t| t.id);
                for tab in &mut window.tabs.items {
                    if matches!(
                        tab.content.lifecycle.phase,
                        Phase::Sleeping | Phase::Pending | Phase::ResumeFailed
                    ) {
                        let success = resume_page(&tab.content.engine).is_ok();
                        tab.content.lifecycle.resumed(success);
                        if !success {
                            window.notice="A tab did not resume after an event-loop pause. Select it and use Wake tab; the page was preserved.".into();
                        }
                    }
                    tab.content.lifecycle.visible(true, started.elapsed());
                    tab.content
                        .lifecycle
                        .visible(active == Some(tab.id), started.elapsed());
                    tab.content.lifecycle.defer(started.elapsed());
                }
            }
            return true;
        }
        let current = self.current;
        let mut changed = false;
        if self
            .offer
            .as_ref()
            .is_some_and(|o| o.at.elapsed() > OFFER_LIFETIME)
        {
            self.offer = None;
            changed = true;
        }
        // A first page never waits long for the login helper.
        for window in &mut self.windows {
            for tab in &window.tabs.items {
                if let Some(engine) = tab.content.engine.system()
                    && engine
                        .held_since()
                        .is_some_and(|at| at.elapsed() > HELPER_WAIT)
                    && engine.release().is_err()
                {
                    window.notice = "A page could not load.".into();
                }
            }
        }
        for index in 0..self.windows.len() {
            self.current = index;
            changed |= self.background_window();
        }
        self.current = current;
        changed
    }

    /// Sleep and wake decisions for the tabs of the window being handled.
    fn background_window(&mut self) -> bool {
        let now = self.started.elapsed();
        let mut changed = false;
        let ids: Vec<_> = self.tabs.items.iter().map(|tab| tab.id).collect();
        for id in ids {
            let Some(tab) = self.tabs.items.iter().find(|tab| tab.id == id) else {
                continue;
            };
            // Only the system engine sleeps; a page drawn by another engine stays awake.
            let Some(engine) = tab.content.engine.system() else {
                continue;
            };
            let protection = self.suspension_protection(id, false);
            if protection.protected() || !self.settings.automatic_suspension {
                if matches!(
                    tab.content.lifecycle.phase,
                    Phase::Sleeping | Phase::Pending
                ) {
                    let success = native_background::resume(&engine.view).is_ok();
                    if let Some(tab) = self.tabs.get_mut(id) {
                        tab.content.lifecycle.resumed(success);
                        tab.content.lifecycle.defer(now);
                    }
                    changed = true;
                }
                continue;
            }
            if tab.content.lifecycle.pending_expired(now) {
                let resumed = native_background::resume(&engine.view).is_ok();
                if let Some(tab) = self.tabs.get_mut(id) {
                    if resumed {
                        tab.content.lifecycle.unsupported();
                    } else {
                        tab.content.lifecycle.resumed(false);
                        self.notice = "A timed-out sleeping tab could not resume. Select it and use Wake tab to retry.".into();
                    }
                }
                changed = true;
                continue;
            }
            if tab.content.lifecycle.phase != Phase::Awake {
                continue;
            }
            let audio = match native_background::playing_audio(&engine.view) {
                Ok(value) => value,
                Err(_) => {
                    if let Some(tab) = self.tabs.get_mut(id) {
                        tab.content.lifecycle.unsupported();
                    }
                    changed = true;
                    continue;
                }
            };
            let protection = self.suspension_protection(id, audio);
            let handing_over = self
                .windows
                .iter()
                .any(|w| w.outgoing.is_some_and(|(_, kept)| kept == id));
            if let Some(tab) = tab_in(&mut self.windows, id)
                && let Some(ticket) = tab.content.lifecycle.request(
                    now,
                    Duration::from_secs(self.settings.suspend_after_seconds),
                    true,
                    protection,
                )
            {
                // WebView2 suspends only a hidden view: a page still kept up for a
                // tab switch is hidden now (its handover ending later hides it again).
                if handing_over {
                    let _ = tab.content.engine.set_visible(false);
                }
                let Some(engine) = tab.content.engine.system() else {
                    continue;
                };
                if native_background::suspend(&engine.view, self.proxy.clone(), id, ticket).is_err()
                {
                    tab.content.lifecycle.unsupported();
                }
                changed = true;
            }
        }
        changed
    }
    fn suspension_result(&mut self, id: TabId, ticket: u64, success: bool) {
        let protection = self.suspension_protection(id, false);
        if let Some(tab) = tab_in(&mut self.windows, id) {
            let eligible = self.settings.automatic_suspension && !protection.protected();
            if !eligible
                || tab.content.lifecycle.generation != ticket
                || tab.content.lifecycle.phase != Phase::Pending
            {
                if success {
                    let resumed = resume_page(&tab.content.engine).is_ok();
                    tab.content.lifecycle.resumed(resumed);
                    tab.content.lifecycle.defer(self.started.elapsed());
                }
            } else {
                tab.content
                    .lifecycle
                    .complete(ticket, success, self.started.elapsed());
            }
        }
    }

    fn begin_clear(
        &mut self,
        request: ClearRequest,
        revoke: Option<(String, security::Capability)>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        request.validate()?;
        if self.downloads.borrow().active_count() > 0 {
            return Err("Cancel or finish all downloads before clearing browsing data.".into());
        }
        let neutral = self.prepare_page("about:blank")?;
        self.filter = Filter::default();
        self.permissions.borrow_mut().cancel_all();
        self.popups.borrow_mut().clear();
        self.next_clear += 1;
        self.permissions.borrow_mut().enabled = false;
        self.clearing = Some(Clearing {
            failed: false,
            ticket: self.next_clear,
            request: request.clone(),
            revision: 0,
            library_done: !(request.history || request.permissions),
            engine_done: false,
            started: Instant::now(),
            started_native: false,
            results: Vec::new(),
        });
        // Cleared data must not be reachable again through "reopen closed tab" or
        // "reopen closed window", and no other window may keep a document open.
        self.closed.clear();
        self.closed_windows.clear();
        let keep = self.windows[self.current].window.id();
        while self.windows.len() > 1 {
            let other = self
                .windows
                .iter()
                .position(|w| w.window.id() != keep)
                .unwrap_or(0);
            self.retire_window(other, false);
        }
        self.current = 0;
        // Keep monotonically increasing tab IDs so late events cannot target a new tab.
        for tab in std::mem::take(&mut self.tabs.items) {
            self.retire(tab.content);
        }
        self.tabs.push("about:blank".into(), neutral)?;
        self.panel = Some(Panel::Settings);
        self.activate()?;
        if request.session {
            self.settings.restore_session = false;
            let result = self
                .store
                .as_ref()
                .map(|store| store.forget_session(self.settings.clone()))
                .unwrap_or(Ok(()))
                .and_then(|()| privacy::clear_session_backups(&self.profile).map(|_| ()));
            if let Some(clear) = &mut self.clearing {
                clear.failed |= result.is_err();
                clear.results.push(if result.is_ok(){"Saved session URLs and session recovery files cleared; restoration is now disabled."}else{"Session clearing failed or was partial; recovery files may remain."}.into());
            }
        }
        if request.passwords {
            // Rust Browser's own logins; WebView2's leftover saved passwords are
            // cleared with the engine data below.
            self.logins = None;
            self.logins_failed = None;
            self.offer = None;
            self.password_import = None;
            let result = rust_browser::login_store::LoginStore::clear(&self.profile);
            if let Some(clear) = &mut self.clearing {
                clear.failed |= result.is_err();
                clear.results.push(
                    if result.is_ok() {
                        "Saved passwords cleared."
                    } else {
                        "Saved passwords could not be cleared; some may remain."
                    }
                    .into(),
                );
            }
            self.send_logins(None);
        }
        if request.history || request.permissions {
            let action = if let Some((origin, capability)) = revoke {
                Action::SetPermission {
                    origin,
                    capability,
                    decision: None,
                }
            } else {
                Action::ClearLibrary {
                    history: request.history,
                    permissions: request.permissions,
                    confirmed: true,
                }
            };
            if self.library_action(action).is_ok() {
                if let Some(clear) = &mut self.clearing {
                    clear.revision = self.revision;
                }
            } else if let Some(clear) = &mut self.clearing {
                clear.failed = true;
                clear.library_done = true;
                clear
                    .results
                    .push("Application database clearing failed.".into());
            }
        }
        self.inform("Clearing selected data. Tabs were closed; waiting for the blank page and engine confirmation.".into());
        Ok(())
    }
    fn start_engine_clear(&mut self) {
        let Some(clear) = &mut self.clearing else {
            return;
        };
        // Documents of the closed tabs, in every window, must be gone before their
        // data is cleared.
        if clear.started_native
            || self.windows.iter().any(|w| !w.retired.is_empty())
            || !self.closing_windows.is_empty()
        {
            return;
        }
        let Some(tab) = self.windows[self.current].tabs.active() else {
            return;
        };
        let Some(engine) = tab.content.engine.system() else {
            return;
        };
        if tab.content.state.loading || engine.view.url().ok().as_deref() != Some("about:blank") {
            return;
        }
        clear.started_native = true;
        if native_security::clear(
            &engine.view,
            &clear.request,
            false,
            clear.ticket,
            self.proxy.clone(),
        )
        .is_err()
        {
            clear.engine_done = true;
            clear.failed = true;
            clear
                .results
                .push("Engine clearing could not start; its data may remain.".into());
        }
    }
    fn finish_clear(&mut self) {
        let done = self
            .clearing
            .as_ref()
            .is_some_and(|clear| clear.library_done && clear.engine_done);
        if done && let Some(clear) = self.clearing.take() {
            self.permission_lockout |= clear.failed && clear.request.permissions;
            self.permissions.borrow_mut().enabled = !self.permission_lockout;
            let mut text = format!(
                "{} Bookmarks and downloaded files were kept. Library recovery backups were retained and may contain old history or permissions. New browsing can create new data; this is not secure disk erasure.",
                clear.results.join(" ")
            );
            if clear.failed && clear.request.permissions {
                text.push_str(" Website permission requests remain denied until restart because revocation was not fully confirmed.");
            }
            // A clear that did not fully succeed is reported as a problem.
            if clear.failed {
                self.notice = text;
            } else {
                self.inform(text);
            }
            self.persist();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_step_back_to_the_blank_start_is_the_new_tab_page() {
        let page = "https://example.com/";
        // Back from a page to the tab's blank start (the mouse's back button).
        assert!(returned_to_new_tab(page, Some("about:blank"), true));
        // No way forward: a page that opened about:blank itself, or a tab whose
        // first web load has not replaced its initial blank document yet.
        assert!(!returned_to_new_tab(page, Some("about:blank"), false));
        // The blank tab left by clearing data, and tabs already on the new-tab page.
        assert!(!returned_to_new_tab(
            "about:blank",
            Some("about:blank"),
            true
        ));
        assert!(!returned_to_new_tab(
            navigation::HOME,
            Some("about:blank"),
            true
        ));
        // Ordinary back navigation between pages.
        assert!(!returned_to_new_tab(
            page,
            Some("https://example.org/"),
            true
        ));
        assert!(!returned_to_new_tab(page, None, true));
    }
    #[test]
    fn home_keeps_the_new_tab_page_while_the_old_site_is_still_reported() {
        let page = "https://example.com/";
        let mut leaving = false;
        assert_eq!(adopted_address(Some(page), &mut leaving), Some(page.into()));
        assert_eq!(adopted_address(Some("about:blank"), &mut leaving), None);
        assert_eq!(adopted_address(None, &mut leaving), None);
        // After Home: the view still reports the site it is leaving (regression:
        // the first Home showed the hidden blank view under the old address).
        leaving = true;
        assert_eq!(adopted_address(Some(page), &mut leaving), None);
        assert!(leaving);
        assert_eq!(adopted_address(None, &mut leaving), None);
        assert!(leaving);
        // The blank document arrived: later loads (Back, links) are taken again.
        assert_eq!(adopted_address(Some("about:blank"), &mut leaving), None);
        assert!(!leaving);
        assert_eq!(adopted_address(Some(page), &mut leaving), Some(page.into()));
    }
    #[test]
    fn the_unsaved_window_notice_names_each_window() {
        let one = unsaved_notice(&["\"Mail\"".into()]);
        assert!(
            one.starts_with("1 window will not be restored next time"),
            "{one}"
        );
        assert!(one.contains("\"Mail\""), "{one}");
        assert!(one.contains("It stays open now"), "{one}");
        let two = unsaved_notice(&["\"Mail\"".into(), "\"News\"".into()]);
        assert!(
            two.starts_with("2 windows will not be restored next time"),
            "{two}"
        );
        assert!(two.contains("\"Mail\", \"News\""), "{two}");
        assert!(two.contains("They stay open now"), "{two}");
    }
    #[test]
    fn a_profile_held_by_another_window_is_distinguished_from_startup_faults() {
        // Store::open reports the held session lock as WouldBlock.
        let root = std::env::temp_dir().join(format!(
            "rust-browser-start-failure-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (first, _, _) = Store::open(&root, || {}).unwrap();
        let second: Box<dyn std::error::Error> = match Store::open(&root, || {}) {
            Ok(_) => panic!("a second store opened a locked profile"),
            Err(error) => error.into(),
        };
        assert_eq!(start_failure(second.as_ref()), StartFailure::ProfileInUse);
        drop(first);
        let missing: Box<dyn std::error::Error> =
            std::io::Error::from(std::io::ErrorKind::NotFound).into();
        assert_eq!(start_failure(missing.as_ref()), StartFailure::Other);
        let text: Box<dyn std::error::Error> = "WebView2 is unavailable".into();
        assert_eq!(start_failure(text.as_ref()), StartFailure::Other);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn default_apps_uri_is_escaped_and_only_default_apps_can_be_opened() {
        assert_eq!(
            escape_component("Rust Browser validation 01ab"),
            "Rust%20Browser%20validation%2001ab"
        );
        assert_eq!(escape_component("a&b=c?d#e/f"), "a%26b%3Dc%3Fd%23e%2Ff");
        assert!(!launch_settings("https://example.com/"));
        assert!(!launch_settings("ms-settings:privacy-webcam"));
        assert!(launch_settings(
            "ms-settings:defaultapps?registeredAppUser=Rust%20Browser"
        ));
        OPENED_SETTINGS.with(|opened| {
            assert_eq!(
                *opened.borrow(),
                vec!["ms-settings:defaultapps?registeredAppUser=Rust%20Browser".to_string()]
            )
        });
    }

    #[test]
    fn engine_restarts_are_bounded_within_the_window_and_allowed_again_after_it() {
        let start = Instant::now();
        let mut history = Vec::new();
        for attempt in 0..MAX_ENGINE_RESTARTS {
            assert!(admit_engine_restart(
                &mut history,
                start + Duration::from_secs(attempt as u64)
            ));
        }
        assert!(!admit_engine_restart(
            &mut history,
            start + Duration::from_secs(10)
        ));
        assert!(admit_engine_restart(
            &mut history,
            start + ENGINE_RESTART_WINDOW + Duration::from_secs(5)
        ));
    }
    #[test]
    fn server_error_statuses_have_specific_non_connection_messages() {
        assert!(http_status_message(404).contains("HTTP 404: the page was not found"));
        assert!(http_status_message(429).contains("too many requests"));
        assert!(http_status_message(503).contains("retry later"));
        for code in [400, 401, 403, 404, 418, 500, 503] {
            let message = http_status_message(code);
            assert!(!message.starts_with("Error:") && !message.contains("connection"));
        }
    }
}

#[cfg(test)]
#[path = "app_validation.rs"]
mod validation;

#[cfg(test)]
#[path = "benchmark_probe.rs"]
mod benchmark_probe;

#[cfg(test)]
#[path = "ux_validation.rs"]
mod ux_validation;

#[cfg(test)]
#[path = "compat_validation.rs"]
mod compat_validation;

#[cfg(test)]
#[path = "daily_validation.rs"]
mod daily_validation;

#[cfg(test)]
#[path = "survey_validation.rs"]
mod survey_validation;

#[cfg(test)]
#[path = "reliability_validation.rs"]
mod reliability_validation;

#[cfg(test)]
#[path = "toolbar_validation.rs"]
mod toolbar_validation;

#[cfg(test)]
#[path = "keyboard_validation.rs"]
mod keyboard_validation;

#[cfg(test)]
#[path = "edit_menu_validation.rs"]
mod edit_menu_validation;

#[cfg(test)]
#[path = "windows_validation.rs"]
mod windows_validation;

#[cfg(test)]
#[path = "basics_validation.rs"]
mod basics_validation;

/// Why the browser window could not be created.
#[derive(Debug, PartialEq, Eq)]
pub enum StartFailure {
    /// Another normal window already holds this profile. Not a fault.
    ProfileInUse,
    Other,
}
fn start_failure(error: &(dyn std::error::Error + 'static)) -> StartFailure {
    match error.downcast_ref::<std::io::Error>() {
        Some(error) if error.kind() == std::io::ErrorKind::WouldBlock => StartFailure::ProfileInUse,
        _ => StartFailure::Other,
    }
}

/// What the first window of this process starts with.
struct Start {
    profile: PathBuf,
    /// The profile's id and the Default profile's folder (see `profiles`).
    profile_id: String,
    profiles_root: PathBuf,
    private: bool,
    links: Vec<String>,
    /// The normal profile's lock, taken before the event loop existed.
    lock: Option<std::fs::File>,
}

struct App {
    session: Option<Session>,
    /// Consumed by the first `resumed`.
    start: Option<Start>,
    proxy: EventLoopProxy<Event>,
    failure: Option<StartFailure>,
    modifiers: ModifiersState,
    /// Set once the window is closing: when the hidden views may be destroyed.
    closing: Option<Instant>,
}
impl App {
    /// Hide everything now and destroy the views after `RETIRE_DELAY`, for the same
    /// reason closed tabs are retired: destroying a visible view can crash the
    /// WebView2 browser process while it is writing profile data.
    fn begin_shutdown(&mut self) {
        if self.closing.is_some() {
            return;
        }
        if let Some(session) = &mut self.session {
            // Later launches then wait for the lock instead of being answered.
            session.handoff = None;
            session.record_navigation_failures(true);
            // The last titles too, whenever others were saved.
            session.titles_saved = Turns::new(&TITLES_SAVED);
            session.persist();
            for window in &session.windows {
                window.window.set_visible(false);
                for tab in &window.tabs.items {
                    let _ = tab.content.engine.set_visible(false);
                }
                let _ = window.toolbar.set_visible(false);
            }
        }
        self.closing = Some(Instant::now() + RETIRE_DELAY);
    }
}
impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.session.is_some() {
            return;
        }
        let Some(start) = self.start.take() else {
            event_loop.exit();
            return;
        };
        match Session::create(event_loop, self.proxy.clone(), start) {
            Ok(mut session) => {
                session.render_all();
                self.session = Some(session);
            }
            Err(error) => {
                self.failure = Some(start_failure(error.as_ref()));
                event_loop.exit();
            }
        }
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(session) = &mut self.session
            && !session.select_window(id)
        {
            return;
        }
        match event {
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            // Child controllers handle focused-webpage input. This covers the native
            // parent receiving focus before a child has been selected after startup.
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                let key = match event.logical_key {
                    Key::Character(ref value) if matches!(value.as_str(), "=" | "+") => 0xbb,
                    Key::Character(ref value) if value.as_str() == "-" => 0xbd,
                    Key::Character(value) if value.len() == 1 => {
                        value.as_bytes()[0].to_ascii_uppercase() as u32
                    }
                    Key::Named(NamedKey::F4) => 0x73,
                    Key::Named(NamedKey::Home) => 0x24,
                    Key::Named(NamedKey::F5) => 0x74,
                    Key::Named(NamedKey::PageUp) => 0x21,
                    Key::Named(NamedKey::PageDown) => 0x22,
                    Key::Named(NamedKey::F6) => 0x75,
                    Key::Named(NamedKey::F7) => 0x76,
                    Key::Named(NamedKey::Tab) => 0x09,
                    Key::Named(NamedKey::Escape) => 0x1b,
                    Key::Named(NamedKey::ArrowLeft) => 0x25,
                    Key::Named(NamedKey::ArrowRight) => 0x27,
                    _ => 0,
                };
                if let Some(command) = ui::shortcut(
                    key,
                    self.modifiers.control_key(),
                    self.modifiers.alt_key(),
                    self.modifiers.shift_key(),
                ) {
                    self.user_event(event_loop, Event::Command(command));
                }
            }
            // While shutting down, Windows activates the next window as each is
            // hidden; that must not change which window was saved as the main one.
            WindowEvent::Focused(true) if self.closing.is_some() => {}
            WindowEvent::Focused(true) => {
                if let Some(session) = &mut self.session {
                    let id = session.window.id();
                    session.focused(id);
                    // WebView2 takes the keyboard back by itself; a page area
                    // has to ask for it, and only if it had it.
                    let wants_focus = session
                        .tabs
                        .active()
                        .and_then(|tab| tab.content.engine.own())
                        .is_some_and(|own| own.area().wants_focus_back());
                    if wants_focus {
                        // The toolbar instead while a dropdown is open.
                        let _ = session.focus_active();
                    }
                    // Windows and WebView2 restore keyboard focus inside the window;
                    // moving it here as well makes several windows trade focus forever.
                    session.claim_permissions();
                    session.persist();
                    session.render_all();
                }
            }
            WindowEvent::CloseRequested => {
                if let Some(session) = &mut self.session
                    && session.clearing.is_some()
                {
                    session.notice =
                        "Wait for the clearing result before closing the browser.".into();
                    session.render_all();
                    return;
                }
                // Closing one of several windows closes only that window.
                if let Some(session) = &mut self.session
                    && session.windows.len() > 1
                {
                    session.close_window();
                    return;
                }
                self.begin_shutdown();
                event_loop.set_control_flow(ControlFlow::Poll);
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(session) = &mut self.session {
                    session.close_extension_popup(false);
                    if session.resize().is_err() {
                        session.notice = "Could not resize webpage.".into();
                    }
                    session.render_all();
                }
                if let Some(session) = &mut self.session
                    && session.focus_pending
                    && session.focus_active().is_err()
                {
                    session.notice =
                        "Could not focus the selected tab. Select it again to retry.".into();
                    session.render_all();
                }
            }
            _ => {}
        }
    }
    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
        let event = match event {
            Event::HandOff(request, reply) => {
                use rust_browser::handoff::Status;
                let status = match &mut self.session {
                    _ if self.closing.is_some() => Status::Closing,
                    Some(session) => session.hand_off(event_loop, request),
                    None => Status::Busy,
                };
                let _ = reply.send(status);
                return;
            }
            other => other,
        };
        if self.closing.is_some() {
            return;
        }
        let event = match &mut self.session {
            Some(session) => session.route(event),
            None => event,
        };
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.private && s.tabs.items.len() == 1 && s.clearing.is_none())
            && (matches!(&event, Event::Command(Command::CloseActive))
                || matches!(&event,Event::PageClose(id) if self.session.as_ref().is_some_and(|s|s.tabs.active().is_some_and(|t|t.id==*id && t.content.opener.is_some()))))
        {
            self.begin_shutdown();
            event_loop.set_control_flow(ControlFlow::Poll);
            return;
        }
        let Some(session) = &mut self.session else {
            return;
        };
        match &event {
            Event::Command(Command::NewWindow) => {
                if let Err(message) = session.open_window(event_loop, None, true) {
                    session.notice = message;
                    session.render_all();
                }
                return;
            }
            Event::Command(Command::OpenSavedWindow(url)) => {
                let result = rust_browser::library::bookmark_url(url)
                    .map_err(|e| e.to_string())
                    .and_then(|url| {
                        let snapshot = storage::WindowSnapshot {
                            tabs: vec![url],
                            ..Default::default()
                        };
                        session.open_window(event_loop, Some(snapshot), true)
                    });
                if let Err(message) = result {
                    session.notice = message;
                    session.render_all();
                }
                return;
            }
            Event::Command(Command::ReopenClosedWindow) => {
                if let Err(message) = session.reopen_window(event_loop) {
                    session.notice = message;
                    session.render_all();
                }
                return;
            }
            Event::Command(Command::CloseWindow) => {
                if session.clearing.is_some() {
                    session.notice =
                        "Wait for the clearing result before closing the browser.".into();
                    session.render_all();
                    return;
                }
                if session.windows.len() > 1 {
                    session.close_window();
                    return;
                }
                self.begin_shutdown();
                event_loop.set_control_flow(ControlFlow::Poll);
                return;
            }
            Event::Command(Command::ExitBrowser) => {
                if session.clearing.is_some() {
                    session.notice =
                        "Wait for the clearing result before closing the browser.".into();
                    session.render_all();
                    return;
                }
                self.begin_shutdown();
                event_loop.set_control_flow(ControlFlow::Poll);
                return;
            }
            _ => {}
        }
        match event {
            // Answered before the closing check above; routed to Command.
            Event::HandOff(..) | Event::WindowCommand(..) => {}
            Event::DiagnosticsUpdated(report) => {
                if report.previous_exit_unclean && !session.diagnostic_warning_shown {
                    session.diagnostic_warning_shown = true;
                    session.notice = "Rust Browser did not close properly last time. Your tabs were reopened from the last save; anything typed into pages since then may be lost.".into();
                }
            }
            Event::EngineProcess(id, failure) => session.process_failed(id, failure),
            Event::SideReady(source) => session.side_ready(source),
            Event::ToolbarProcess(source, failure) => {
                // A side view's own process: rebuild it; otherwise the toolbar's rules.
                let side = failure != crate::native_activity::Failure::Unresponsive
                    && failure != crate::native_activity::Failure::Helper
                    && session.side_failed(source);
                if !side {
                    session.toolbar_failed(source, failure);
                }
            }
            Event::ZoomChanged(id) => {
                // Read the current controller, never a potentially stale event value.
                if !session.tabs.active().is_some_and(|tab| tab.id == id) { return; }
            },
            Event::FindResult(id, success) => {
                if !success && session.tabs.active().is_some_and(|tab| tab.id == id) {
                    session.notice = "Find in page could not open. Try again after the page finishes loading.".into();
                }
            }
            Event::ToolbarResponsive(source, ticket) => {
                if source == session.toolbar_source
                    && session.toolbar_probe.is_some_and(|(_, active)| active == ticket) {
                    session.toolbar_probe = None;
                }
            }
            Event::PopupRequested(ticket) => {
                if let Err(error) = session.open_popup(ticket) {
                    session.notice = format!("Error: {error}");
                }
            }
            Event::PopupBlocked => {
                session.notice =
                    "Popup blocked: only user-initiated HTTP(S) or blank popups are supported."
                        .into()
            }
            Event::PageClose(id) => {
                if session
                    .tabs
                    .items
                    .iter()
                    .any(|t| t.id == id && t.content.opener.is_some())
                {
                    let _ = session.close_tab(id);
                }
            }
            Event::Fullscreen(id, enabled) => {
                if session.tabs.active().is_some_and(|t| t.id == id) {
                    session.close_extension_popup(false);
                    session.fullscreen = enabled.then_some(id);
                    session.update_fullscreen_notice();
                    set_window_fullscreen(&session.window, enabled);
                    let _ = session.resize();
                }
            }
            Event::SuspensionResult{id,ticket,success}=>session.suspension_result(id,ticket,success),
            // The request opens under the site-information badge, over the page that
            // asked; a full panel would hide that page, so it closes.
            Event::PermissionPrompt=>{session.filter=Filter::default();session.panel=None;let _=session.activate();}
            Event::EngineCleared{startup,success,ticket}=>{
                if startup {
                    if success {session.diagnostics.record(DiagnosticCode::Started);session.permissions.borrow_mut().enabled=true;session.ready=true;for window in &mut session.windows {for tab in window.tabs.items.iter().filter(|t|t.content.engine.system().is_some()) {if content_target(&tab.url).map_err(Box::<dyn std::error::Error>::from).and_then(|target|tab.content.engine.load(&target)).is_err(){window.notice="A restored tab could not load.".into();}}}}
                    else {session.diagnostics.record(DiagnosticCode::EngineClearFailed);session.notice="Security initialization failed. Websites remain unloaded; update WebView2 and restart.".into();}
                } else if let Some(clear)=&mut session.clearing && clear.ticket==ticket {
                    clear.engine_done=true;clear.failed |= !success;
                    if clear.request.history || clear.request.cookies || clear.request.cache || clear.request.permissions {
                        clear.results.push(if success {"WebView2 confirmed clearing the selected engine data."}else{"WebView2 reported a clearing failure; some engine data may remain."}.into());
                    }
                }
            }
            Event::Library(library_worker::Reply { suggestions: Some(found), .. }) => {
                if session.select_window(WindowId::from(found.window)) {
                    let _ = session.toolbar.evaluate_script(&crate::ui::suggestions_script(&found));
                }
            }
            Event::Library(reply) => {
                if let Some(data)=&reply.data {session.permissions.borrow_mut().rules=data.permissions.clone();}
                if let Some(clear)=&mut session.clearing && clear.revision==reply.revision && !clear.library_done {
                    clear.library_done=true;clear.failed |= reply.message.is_some();
                    clear.results.push(if reply.message.is_none(){"Selected application history/permission records cleared."}else{"Application database clearing failed; records may remain."}.into());
                }
                if let Some(message) = reply.message {
                    session.diagnostics.record(DiagnosticCode::LibraryFailed);
                    session.notice = message;
                }
                if let Some(summary) = reply.summary {
                    session.inform(summary);
                }
                if reply.revision == session.revision
                    && let Some(data) = reply.data
                {
                    session.library_data = *data;
                }
            }
            Event::DownloadStopped(id, reason) => {
                session.diagnostics.record(DiagnosticCode::DownloadStopped);
                session.downloads.borrow_mut().stopped(id, reason)
            }
            Event::DownloadTick => {
                session.downloads.borrow_mut().poll(&session.proxy);
            }
            Event::NavigationBlocked(id) => {
                if session.tabs.items.iter().any(|tab| tab.id == id) {
                    session.notice = "A link to an app or unsupported address was blocked. Only http:// and https:// addresses open here; the page is unchanged.".into();
                }
            }
            Event::DownloadRequested(id, tab_id) => {
                session.download_requested(tab_id);
                let owner=match session.window.window_handle().map(|handle|handle.as_raw()){
                    Ok(RawWindowHandle::Win32(handle))=>handle.hwnd.get(),
                    _=>{session.downloads.borrow_mut().destination(id,Err("Could not identify the browser window for destination selection.".into()));return;}
                };
                let proxy = session.proxy.clone();
                if std::thread::Builder::new()
                    .name("download-folder-picker".into())
                    .spawn(move || {
                        let result = native_downloads::choose_folder(owner);
                        if let Ok(Some(folder))=&result {
                            let notice=rust_browser::download_recovery::staging_notice(&rust_browser::download_recovery::clean_empty_abandoned(folder));
                            if let Some(notice)=notice {let _=proxy.send_event(Event::DownloadRecovery(notice));}
                        }
                        let _ = proxy.send_event(Event::DownloadDestination(id, result));
                    })
                    .is_err()
                {
                    session
                        .downloads
                        .borrow_mut()
                        .destination(id, Err("Could not start the folder picker.".into()));
                }
                let _ = session.open_library(Panel::Downloads);
            }
            Event::WallpaperChosen(result) => match result {
                Ok(None) => {}
                Ok(Some(url)) => {
                    session.settings.newtab_background = rust_browser::settings::Background::Image;
                    let script = rust_browser::wallpaper::script(Some(&url));
                    for window in &session.windows {
                        let _ = window.toolbar.evaluate_script(&script);
                    }
                    session.persist();
                }
                Err(message) => session.notice = message,
            },
            Event::WallpaperLoaded(window, url) => {
                if session.select_window(window) {
                    let _ = session
                        .toolbar
                        .evaluate_script(&rust_browser::wallpaper::script(url.as_deref()));
                }
            }
            Event::BookmarkFile(result) => match result {
                Ok(None) => {}
                Ok(Some(bytes)) => match rust_browser::bookmark_import::parse(&bytes) {
                    Ok(parsed) => {
                        if let Err(error) = session.library_action(Action::ImportBookmarks(parsed)) {
                            session.notice = error.to_string();
                        }
                    }
                    Err(error) => session.notice = error.message(),
                },
                Err(message) => session.notice = message,
            },
            Event::PasswordFile(window, read) => {
                // A window closed meanwhile leaves the outcome to the focused one.
                session.select_window(window);
                session.import_passwords(read);
            }
            Event::Extension(reply) => session.extension_reply(reply),
            Event::BuiltInUnpacked(result) => session.built_in_unpacked(result),
            Event::ExtensionPopupTarget(ticket, origin) => {
                session.extension_popup_target(ticket, origin)
            }
            Event::ExtensionPopup(ticket, report) => session.extension_popup_report(ticket, report),
            // Shown by the render that follows every event.
            Event::Blocked(_) => {}
            Event::ToolbarAutofillCleared(success) => {
                if success && !session.private {
                    session.settings.toolbar_autofill_cleared = true;
                    session.persist();
                }
            }
            Event::DownloadDestination(id, result) => {
                session.downloads.borrow_mut().destination(id, result)
            }
            Event::DownloadRejected=>session.notice="A download from this address is already active, or the download limit was reached.".into(),
            Event::DownloadFinished(id, result) => {
                if result.is_err() { session.diagnostics.record(DiagnosticCode::DownloadFailed); }
                session.downloads.borrow_mut().finished(id, result)
            }
            Event::DownloadRecovery(notice)=>session.notice=notice,
            Event::Command(command) => {
                if let Err(error) = session.command(command) {
                    session.diagnostics.record(DiagnosticCode::CommandFailed);
                    session.notice = format!("Error: {error}");
                }
            }
            // The tab may have been closed since, also because data is being cleared.
            Event::OpenInOwnEngine(id, place) => {
                if session.tabs.items.iter().any(|tab| tab.id == id) {
                    if let Err(error) = session.open_in_own_engine(place) {
                        session.notice = error.to_string();
                    }
                    session.persist();
                }
            }
            Event::Page(id, event) => session.page_event(id, event),
            Event::Forms(id, heard) => session.forms_heard(id, heard),
            // Each tab it has something for is looked at by itself.
            Event::OwnNetwork => {
                session.own_network_sent();
                return;
            }
            Event::OwnPage(id) => {
                if !session.own_page_sent(id) {
                    return;
                }
            }
            // The page was pressed while a dropdown was open over it: close it, as
            // a press anywhere else in the toolbar would.
            Event::PageFocused(id) => {
                // Focus the browser itself moved to the page as the previous dropdown
                // closed arrives within moments; a press on the page comes later.
                let settled = session
                    .menu_opened_at
                    .is_none_or(|at| at.elapsed() >= MENU_FOCUS_GRACE);
                if session.menu_open
                    && settled
                    && session.tabs.active().is_some_and(|tab| tab.id == id)
                    && session
                        .toolbar
                        .evaluate_script("typeof closeDropdown==='function'&&closeDropdown(false)")
                        .is_err()
                {
                    session.diagnostics.record(DiagnosticCode::CommandFailed);
                }
            }
            Event::StorageError => {
                session.diagnostics.record(DiagnosticCode::SessionSaveFailed);
                *session.last_snapshot.borrow_mut()=None;
                session.notice =
                    "Error: Session could not be saved. Check profile access and disk space.".into()
            }
        }
        session.finish_clear();
        session.render_all();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(deadline) = self.closing {
            if Instant::now() >= deadline {
                self.session = None;
                event_loop.exit();
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
            return;
        }
        if let Some(session) = &mut self.session {
            session.look_at_own_pages();
            let current = session.current;
            for index in 0..session.windows.len() {
                session.current = index;
                if session
                    .toolbar_probe
                    .is_some_and(|(at, _)| Instant::now() >= at)
                {
                    session.toolbar_failed(
                        session.toolbar_source,
                        crate::native_activity::Failure::Renderer,
                    );
                    session.render_all();
                }
            }
            session.current = current.min(session.windows.len() - 1);
            if session.engine_lost {
                session.recover_engine();
                session.render_all();
            }
            let probes = session
                .windows
                .iter()
                .filter_map(|w| w.toolbar_probe.map(|(at, _)| at))
                .min();
            let recording = match (session.record_navigation_failures(false), probes) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let retiring = match (session.reap_retired(), recording) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let retiring = match (session.expire_fullscreen_notices(), retiring) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let retiring = match (session.finish_handovers(), retiring) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let retiring = match (session.pass_titles_on(), retiring) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            session.popups.borrow_mut().expire();
            if session.background_tick() {
                session.render_all();
            }
            if session.permissions.borrow_mut().expire() {
                session.render_all();
            }
            if session
                .clearing
                .as_ref()
                .is_some_and(|c| c.started.elapsed() > Duration::from_secs(60))
            {
                session.clearing = None;
                session.permission_lockout = true;
                session.notice =
                    "Clearing timed out. Completion is unconfirmed; some data may remain. Website permission requests remain denied until restart.".into();
                session.render_all();
            }
            if session.downloads.borrow_mut().poll(&session.proxy) {
                session.render_all();
            }
            let periodic = if session.downloads.borrow().active_count() > 0
                || session.permissions.borrow().prompt().is_some()
                || session.clearing.is_some()
            {
                Some(Instant::now() + Duration::from_millis(250))
            } else if session.settings.automatic_suspension && session.tabs.items.len() > 1 {
                Some(session.next_background)
            } else {
                None
            };
            // Wake for whichever comes first; idle sessions still wait without polling.
            event_loop.set_control_flow(match (periodic, retiring) {
                (Some(a), Some(b)) => ControlFlow::WaitUntil(a.min(b)),
                (Some(at), None) | (None, Some(at)) => ControlFlow::WaitUntil(at),
                (None, None) => ControlFlow::Wait,
            });
        }
    }
}

/// Run the browser. A normal launch takes the profile lock before any window or
/// event loop exists: when another normal window holds it this returns
/// `ProfileInUse` at once, so the caller can hand its links over instead.
pub fn run(
    root: &std::path::Path,
    profile_id: &str,
    private: bool,
    links: Vec<String>,
) -> Result<(), StartFailure> {
    let profile = rust_browser::profiles::dir(root, profile_id).map_err(|_| StartFailure::Other)?;
    let lock = if private {
        None
    } else {
        Some(storage::lock(&profile).map_err(|error| start_failure(&error))?)
    };
    let event_loop = EventLoop::<Event>::with_user_event()
        .build()
        .map_err(|_| StartFailure::Other)?;
    let mut app = App {
        session: None,
        start: Some(Start {
            profile,
            profile_id: profile_id.to_string(),
            profiles_root: root.to_path_buf(),
            private,
            links,
            lock,
        }),
        proxy: event_loop.create_proxy(),
        failure: None,
        modifiers: ModifiersState::default(),
        closing: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|_| StartFailure::Other)?;
    app.failure.map_or(Ok(()), Err)
}
