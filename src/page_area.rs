//! The page area of an own-engine tab: a child window of the browser window
//! that the browser paints the page's picture into. It is placed, shown,
//! hidden and stacked like a WebView2 view's host window, so window layout and
//! the tab-switch handover treat both alike.
//!
//! It shows only the browser's own copy of a picture (converted once more into
//! its own buffer here); nothing the page process can reach is ever painted.
//! It is hidden while its tab shows the stopped page, which is in the
//! toolbar page.
//!
//! It takes the keyboard when it is clicked or its tab is selected. Every key
//! is offered to the browser's shortcuts first ([`Listener::shortcut`]); the
//! others, typed text, the wheel, pointer moves and clicks wait here as [`Input`] until
//! the tab takes them ([`PageAreaWindow::take_input`]). The window procedure
//! itself never calls into the tab, as Windows also calls it in the middle of
//! the browser's own calls.
use page_bridge::{
    host::Picture,
    message::{Button, Key, Modifiers, Press},
};
use std::{
    cell::{Cell, RefCell},
    sync::{Arc, OnceLock},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CreateSolidBrush, DIB_RGB_COLORS,
            DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT, ScreenToClient,
            SetDIBitsToDevice,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetDoubleClickTime, GetFocus, GetKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW,
                ReleaseCapture, SetCapture, SetFocus, VK_APPS, VK_CONTROL, VK_F10, VK_MENU,
                VK_SHIFT,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GWLP_USERDATA,
                GetAncestor, GetClientRect, GetMessageTime, GetParent, GetSystemMetrics,
                GetWindowLongPtrW, IDC_ARROW, KillTimer, LoadCursorW, RegisterClassExW,
                SM_CXDOUBLECLK, SM_CYDOUBLECLK, SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES,
                SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetTimer, SetWindowLongPtrW,
                SetWindowPos, ShowWindow, SystemParametersInfoW, WINDOW_EX_STYLE,
                WM_CAPTURECHANGED, WM_CHAR, WM_CONTEXTMENU, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP,
                WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
                WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT,
                WM_RBUTTONDOWN, WM_SETFOCUS, WM_SYSCHAR, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW,
                WS_CHILD, WS_CLIPSIBLINGS, WS_POPUP,
            },
        },
    },
    core::{PCWSTR, w},
};

const CLASS: PCWSTR = w!("RustBrowserPageArea");

/// What a person did in the page area, for the page. Positions and distances
/// are in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    Text(String),
    /// The person asked for what is marked. A key that is held down asks once.
    Copy,
    /// Also outside the area while the main button is `held` down. Past its edges that comes
    /// again and again, so that the page goes on scrolling.
    PointerMoved {
        x: f32,
        y: f32,
        held: bool,
    },
    /// How far to the right and down the page the turn asks to go.
    Wheel {
        x: f32,
        y: f32,
    },
    /// A button went down or came up at this point.
    PointerButton {
        x: f32,
        y: f32,
        button: Button,
    },
    /// The person asked for a menu: with the pointer at this point, or with the keyboard.
    Menu {
        at: Option<(f32, f32)>,
    },
    Focus(bool),
}

/// Whether this key copies, as in every Windows program.
fn copies(key: Key, modifiers: Modifiers) -> bool {
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    modifiers == control && matches!(key, Key::Character('c') | Key::Insert)
}

/// What the page area tells the browser as it happens, on the window's thread.
pub struct Listener {
    /// A key went down: its virtual-key code, the modifiers and whether it
    /// repeats. True if it is one of the browser's shortcuts, which the page
    /// then never sees.
    pub shortcut: Box<dyn Fn(u32, Modifiers, bool) -> bool>,
    /// The page area took the keyboard.
    pub focused: Box<dyn Fn()>,
    /// Input is waiting in [`PageAreaWindow::take_input`].
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

/// What the window procedure works with.
struct Shared {
    frame: RefCell<Frame>,
    input: RefCell<Vec<Input>>,
    listener: Listener,
    focused: Cell<bool>,
    /// The keyboard went to another window of the desktop, so it comes back
    /// here with the browser window.
    left_with_focus: Cell<bool>,
    /// The first half of a character Windows sends in two.
    half: Cell<Option<u16>>,
    /// How far the wheel turned with Ctrl since the last zoom step.
    zoom_turn: Cell<i32>,
    /// The last time the main button went down.
    click: Cell<Option<Click>>,
    /// Where the pointer is while the main button is held down, in screen pixels.
    held_at: Cell<Option<(i16, i16)>>,
    /// [`PAST_EDGE_TIMER`] runs.
    repeats: Cell<bool>,
}

/// One press of the main button.
#[derive(Clone, Copy)]
struct Click {
    /// In milliseconds, from a clock that starts again after 49 days.
    time: u32,
    at: (i16, i16),
    /// How often it went down there by then, each time soon after the last.
    count: u8,
}

impl Click {
    /// A press at this time and point after `last`. As Windows does with double-clicks, it
    /// counts on if it came `within` this time and not further away than half of `size`.
    fn after(
        last: Option<Click>,
        time: u32,
        at: (i16, i16),
        within: u32,
        size: (i32, i32),
    ) -> Click {
        let near = |a: i16, b: i16, size: i32| (i32::from(a) - i32::from(b)).abs() <= size / 2;
        let goes_on = last.filter(|last| {
            time.wrapping_sub(last.time) <= within
                && near(at.0, last.at.0, size.0)
                && near(at.1, last.at.1, size.1)
        });
        let count = goes_on.map_or(1, |last| (last.count + 1).min(Press::MOST_CLICKS));
        Click { time, at, count }
    }
}

/// The timer that repeats where the pointer is while text is marked past the edge or a
/// scrollbar is held, and how often, in milliseconds.
const PAST_EDGE_TIMER: usize = 1;
const PAST_EDGE_PACE: u32 = 16;

/// How wide the page's scrollbars are at 100%, in logical pixels: as wide as Edge's.
const SCROLLBAR: f64 = 15.0;

/// The same in screen pixels at this display scale, whatever the zoom.
pub fn scrollbar(scale: f64) -> u32 {
    (SCROLLBAR * scale).round().max(1.0) as u32
}

/// Whether a point is above, below or beside an area of this size. Its outermost rows and
/// columns count too: on a full screen the pointer cannot go further. So does where it can
/// have a scrollbar, as nobody here knows whether it has one.
fn is_past_edge(at: (i16, i16), size: (i32, i32), scrollbar: u32) -> bool {
    at.0 < 1 || at.1 < 1 || is_on_bar(at, size, scrollbar)
}

/// The width and height of what can be drawn on in a window.
fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut client = RECT::default();
    // SAFETY: only reads the size of a window, into this variable; it stays 0 on failure.
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    (client.right, client.bottom)
}

/// Whether a point is where the page can have a scrollbar, or further that way.
fn is_on_bar(at: (i16, i16), (width, height): (i32, i32), scrollbar: u32) -> bool {
    let is_beyond = |at: i16, side: i32| i64::from(at) >= i64::from(side) - i64::from(scrollbar);
    is_beyond(at.0, width) || is_beyond(at.1, height)
}

/// The bits of a mouse message that say that the main button, Shift and Ctrl are held.
const MAIN_BUTTON: usize = 0x0001;
const SHIFT: usize = 0x0004;
const CONTROL: usize = 0x0008;

impl Shared {
    fn push(&self, input: Input) {
        let mut waiting = self.input.borrow_mut();
        waiting.push(input);
        let first = waiting.len() == 1;
        drop(waiting);
        if first {
            (self.listener.wake)();
        }
    }

    /// A point in screen pixels, as a mouse message names it, in CSS pixels.
    fn point(&self, (x, y): (i16, i16)) -> (f32, f32) {
        let frame = self.frame.borrow();
        let scale = (frame.scale * frame.zoom) as f32;
        (f32::from(x) / scale, f32::from(y) / scale)
    }

    /// One UTF-16 unit of typed text. Control characters are not text: their
    /// keys were sent.
    fn typed(&self, unit: u16) {
        let units = match self.half.take() {
            Some(half) => vec![half, unit],
            None if (0xD800..0xDC00).contains(&unit) => {
                self.half.set(Some(unit));
                return;
            }
            None => vec![unit],
        };
        let text: String = char::decode_utf16(units)
            .filter_map(Result::ok)
            .filter(|c| !c.is_control())
            .collect();
        if !text.is_empty() {
            self.push(Input::Text(text));
        }
    }
}

/// The key a virtual-key code stands for; `None` for modifiers and for keys a
/// page has no use for yet.
fn key(code: u32) -> Option<Key> {
    Some(match code {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0D => Key::Enter,
        0x1B => Key::Escape,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2D => Key::Insert,
        0x2E => Key::Delete,
        _ => {
            // SAFETY: looks a number up in the keyboard layout.
            let character = unsafe { MapVirtualKeyW(code, MAPVK_VK_TO_CHAR) };
            // The high half marks a key that only starts an accented letter.
            let character = char::from_u32(character & 0xFFFF)?;
            if character.is_control() {
                return None;
            }
            Key::Character(character.to_lowercase().next()?)
        }
    })
}

/// The zoom steps, in if positive, of a wheel that had turned `before` since the last one
/// and now `turned` more, and what is left of it. A notch is one step; touchpads and fine
/// wheels send many small parts of one.
fn zoom_steps(before: i32, turned: i16) -> (i32, i32) {
    const NOTCH: i32 = 120;
    let turned = i32::from(turned);
    // The other way starts again.
    let before = if before.signum() == -turned.signum() {
        0
    } else {
        before
    };
    let turn = before + turned;
    (turn / NOTCH, turn % NOTCH)
}

/// How far one notch of the wheel asks to go, in CSS pixels, in an area of `side` CSS
/// pixels that way: Windows' setting in lines or letters (3 unless changed, 100 pixels as
/// in other browsers), or a screen at a time.
fn notch(lines: u32, side: f32) -> f32 {
    if lines == u32::MAX {
        side * 0.875
    } else {
        lines.min(100) as f32 * 100.0 / 3.0
    }
}

/// Where in a window a point of the screen is.
fn on_area(hwnd: HWND, (x, y): (i16, i16)) -> (i16, i16) {
    let mut at = POINT {
        x: x.into(),
        y: y.into(),
    };
    // SAFETY: only reads where the window is, and turns this variable into a point in it.
    let _ = unsafe { ScreenToClient(hwnd, &mut at) };
    (at.x as i16, at.y as i16)
}

/// The signed halves of a message's parameter.
fn halves(value: isize) -> (i16, i16) {
    (value as i16, (value >> 16) as i16)
}

/// What the window shows: the latest picture in Windows' pixel order.
struct Frame {
    width: u32,
    height: u32,
    /// BGRX, four bytes a pixel, row by row from the top-left corner.
    pixels: Vec<u8>,
    /// The picture is shown dimmed: its page is not answering.
    dimmed: bool,
    /// The page's background, around a picture smaller than the area.
    background: COLORREF,
    /// The theme's surface colour, which a picture is dimmed towards.
    surface: COLORREF,
    /// Screen pixels per logical pixel.
    scale: f64,
    /// CSS pixels are this much larger than logical pixels: the tab's zoom.
    zoom: f64,
}

fn colour([red, green, blue]: [u8; 3]) -> COLORREF {
    COLORREF(u32::from_le_bytes([red, green, blue, 0]))
}

/// `a` moved `share` of the way towards `b`, per channel.
fn mix(a: COLORREF, b: COLORREF, share: f64) -> COLORREF {
    let [a, b] = [a.0.to_le_bytes(), b.0.to_le_bytes()];
    let channel = |i: usize| (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * share) as u8;
    COLORREF(u32::from_le_bytes([channel(0), channel(1), channel(2), 0]))
}

/// The colour around a picture until a page's first one brings its own.
const BACKGROUND: COLORREF = COLORREF(0x00FF_FFFF);

pub struct PageAreaWindow {
    hwnd: HWND,
    /// Read by the window procedure; it lives until after the window is
    /// destroyed (see `Drop`).
    shared: Box<Shared>,
}

fn register() -> Result<HINSTANCE, String> {
    static REGISTERED: OnceLock<Result<isize, String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            // SAFETY: registers a window class of this process with a static name
            // and the procedure below; called once.
            unsafe {
                let instance: HINSTANCE = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.to_string())?,
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                if RegisterClassExW(&class) == 0 {
                    return Err(windows::core::Error::from_thread().to_string());
                }
                Ok(instance.0 as isize)
            }
        })
        .clone()
        .map(|instance| HINSTANCE(instance as *mut _))
}

impl PageAreaWindow {
    /// A hidden page area in `parent`. Without a parent (tests only) it is a
    /// hidden top-level window.
    pub fn new(parent: Option<HWND>, listener: Listener) -> Result<PageAreaWindow, String> {
        let instance = register()?;
        let frame = RefCell::new(Frame {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            dimmed: false,
            background: BACKGROUND,
            surface: BACKGROUND,
            scale: 1.0,
            zoom: 1.0,
        });
        let shared = Box::new(Shared {
            frame,
            input: RefCell::new(Vec::new()),
            listener,
            focused: Cell::new(false),
            left_with_focus: Cell::new(false),
            half: Cell::new(None),
            zoom_turn: Cell::new(0),
            click: Cell::new(None),
            held_at: Cell::new(None),
            repeats: Cell::new(false),
        });
        let style = match parent {
            Some(_) => WS_CHILD | WS_CLIPSIBLINGS,
            None => WS_POPUP,
        };
        // SAFETY: creates a window of the class registered above, owned by this
        // thread; `shared` outlives it (see `Drop`), so the pointer stored for the
        // window procedure stays valid while the window exists.
        let hwnd = unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                w!(""),
                style,
                0,
                0,
                1,
                1,
                parent,
                None,
                Some(instance),
                None,
            )
            .map_err(|e| e.to_string())?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*shared as *const Shared as isize);
            hwnd
        };
        Ok(PageAreaWindow { hwnd, shared })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Moves and sizes the area, in the parent's screen pixels.
    pub fn place(&self, x: i32, y: i32, width: i32, height: i32) -> windows::core::Result<()> {
        // SAFETY: moves this thread's own window.
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                width.max(1),
                height.max(1),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }

    pub fn set_visible(&self, visible: bool) {
        // SAFETY: shows or hides this thread's own window without activating it, and
        // gives up the pointer if this window has it.
        unsafe {
            if !visible && self.shared.held_at.get().is_some() {
                let _ = ReleaseCapture();
            }
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }

    /// Takes the keyboard. Every key still goes to the browser's shortcuts first.
    pub fn focus(&self) -> windows::core::Result<()> {
        // SAFETY: moves focus to this thread's own window and reads where it is.
        unsafe {
            match SetFocus(Some(self.hwnd)) {
                // `SetFocus` also returns nothing when no window had focus before.
                Err(error) if GetFocus() != self.hwnd => Err(error),
                _ => Ok(()),
            }
        }
    }

    /// Whether the area had the keyboard when the person went to another
    /// window and the browser window now has it: Windows gives it to that
    /// window, not to what was in use.
    pub fn wants_focus_back(&self) -> bool {
        // SAFETY: reads this thread's focus and this thread's own window's parent.
        let with_browser = unsafe { GetParent(self.hwnd).is_ok_and(|parent| GetFocus() == parent) };
        self.shared.left_with_focus.get() && with_browser
    }

    pub fn is_focused(&self) -> bool {
        self.shared.focused.get()
    }

    /// What was done in the area since the last call, oldest first.
    pub fn take_input(&self) -> Vec<Input> {
        self.shared.input.take()
    }

    /// Shows `picture` from its top-left corner.
    pub fn show(&self, picture: &Picture) {
        {
            let mut frame = self.shared.frame.borrow_mut();
            frame.width = picture.width;
            frame.height = picture.height;
            frame.background = colour(picture.background);
            frame.pixels.clear();
            frame.pixels.reserve(picture.pixels.len());
            for [red, green, blue, _] in picture.pixels.as_chunks::<4>().0 {
                frame.pixels.extend_from_slice(&[*blue, *green, *red, 0]);
            }
        }
        self.repaint();
    }

    /// Shows nothing until the next picture: a page starting again or stopped.
    pub fn clear(&self) {
        {
            let mut frame = self.shared.frame.borrow_mut();
            frame.pixels = Vec::new();
            frame.width = 0;
            frame.height = 0;
            frame.dimmed = false;
            frame.background = BACKGROUND;
        }
        self.repaint();
    }

    /// Frees the picture while the area is hidden. The page's background stays,
    /// to show until the next picture.
    pub fn give_up_picture(&self) {
        let mut frame = self.shared.frame.borrow_mut();
        frame.pixels = Vec::new();
        frame.width = 0;
        frame.height = 0;
    }

    pub fn has_picture(&self) -> bool {
        !self.shared.frame.borrow().pixels.is_empty()
    }

    /// Dims the picture halfway towards the theme's surface while its page is
    /// not answering, or shows it as it is again.
    pub fn set_dimmed(&self, dimmed: bool) {
        let changed =
            std::mem::replace(&mut self.shared.frame.borrow_mut().dimmed, dimmed) != dimmed;
        if changed {
            self.repaint();
        }
    }

    #[cfg(test)]
    pub fn is_dimmed(&self) -> bool {
        self.shared.frame.borrow().dimmed
    }

    /// The theme's surface colour, which a picture is dimmed towards.
    pub fn set_surface(&self, surface: [u8; 3]) {
        self.shared.frame.borrow_mut().surface = colour(surface);
        self.repaint();
    }

    /// Screen pixels per logical pixel, for input.
    pub fn set_scale(&self, scale: f64) {
        self.shared.frame.borrow_mut().scale = scale;
    }

    /// How much larger the page is shown than at 100%, for input.
    pub fn set_zoom(&self, zoom: f64) {
        self.shared.frame.borrow_mut().zoom = zoom;
    }

    fn repaint(&self) {
        // SAFETY: asks Windows to repaint this thread's own window later.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    #[cfg(test)]
    pub fn is_visible(&self) -> bool {
        // SAFETY: reads a flag of this thread's own window.
        unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.hwnd).as_bool() }
    }

    /// Paints the visible window now and reads the pixel Windows then holds at
    /// (`x`, `y`) as RGB, for tests.
    #[cfg(test)]
    pub fn painted_pixel(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC, UpdateWindow};
        // SAFETY: paints and reads this thread's own window; the device context
        // is released before returning.
        unsafe {
            let _ = UpdateWindow(self.hwnd);
            let dc = GetDC(Some(self.hwnd));
            let pixel = GetPixel(dc, x, y);
            ReleaseDC(Some(self.hwnd), dc);
            let [red, green, blue, unset] = pixel.0.to_le_bytes();
            (unset == 0).then_some([red, green, blue])
        }
    }

    /// The size of the picture shown, in screen pixels, for tests.
    #[cfg(test)]
    pub fn shown_size(&self) -> (u32, u32) {
        let frame = self.shared.frame.borrow();
        (frame.width, frame.height)
    }

    /// The pixel last shown at (`x`, `y`) as RGB, for tests.
    #[cfg(test)]
    pub fn shown_pixel(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        let frame = self.shared.frame.borrow();
        if x >= frame.width || y >= frame.height {
            return None;
        }
        let at = ((y * frame.width + x) * 4) as usize;
        let p = frame.pixels.get(at..at + 3)?;
        Some([p[2], p[1], p[0]])
    }
}

impl Drop for PageAreaWindow {
    fn drop(&mut self) {
        // SAFETY: destroys this thread's own window; WM_NCDESTROY clears the
        // pointer to `shared` before `shared` itself is dropped after this.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Paints the frame, filling what it does not cover with the background, and
/// collects input.
///
/// # Safety
/// Called by Windows for windows of `CLASS` on the thread that owns them;
/// `GWLP_USERDATA` holds a live `Shared` or zero.
unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: see the function's contract for `Shared`, which outlives the
    // window. The other calls act on `hwnd`, this thread's own window, or on GDI
    // objects made and freed here, or only read: the keyboard's state, the root
    // of the window that takes focus, the time of the message, what Windows takes for a
    // double-click, and a setting written to a local.
    unsafe {
        let shared = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared).as_ref();
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let frame = shared.and_then(|shared| shared.frame.try_borrow().ok());
                let background = frame.as_ref().map_or(BACKGROUND, |frame| {
                    if frame.dimmed {
                        mix(frame.background, frame.surface, 0.5)
                    } else {
                        frame.background
                    }
                });
                let (width, height) = match frame {
                    Some(frame) if !frame.pixels.is_empty() => {
                        let dimmed;
                        let pixels = if frame.dimmed {
                            // COLORREF holds red, green, blue from its lowest byte.
                            let [red, green, blue, _] = frame.surface.0.to_le_bytes();
                            let [blue, green, red] = [blue, green, red].map(u16::from);
                            dimmed = frame
                                .pixels
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .flat_map(|[b, g, r, _]| {
                                    let half = |a: u8, b: u16| ((u16::from(a) + b) / 2) as u8;
                                    [half(*b, blue), half(*g, green), half(*r, red), 0]
                                })
                                .collect::<Vec<u8>>();
                            &dimmed
                        } else {
                            &frame.pixels
                        };
                        let info = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: frame.width as i32,
                                // Negative: rows from the top.
                                biHeight: -(frame.height as i32),
                                biPlanes: 1,
                                biBitCount: 32,
                                biCompression: BI_RGB.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        SetDIBitsToDevice(
                            dc,
                            0,
                            0,
                            frame.width,
                            frame.height,
                            0,
                            0,
                            0,
                            frame.height,
                            pixels.as_ptr().cast(),
                            &info,
                            DIB_RGB_COLORS,
                        );
                        (frame.width as i32, frame.height as i32)
                    }
                    _ => (0, 0),
                };
                let brush = CreateSolidBrush(background);
                for rest in [
                    RECT {
                        left: width,
                        top: 0,
                        right: client.right,
                        bottom: height.min(client.bottom),
                    },
                    RECT {
                        left: 0,
                        top: height,
                        right: client.right,
                        bottom: client.bottom,
                    },
                ] {
                    if rest.left < rest.right && rest.top < rest.bottom {
                        FillRect(dc, &rest, brush);
                    }
                }
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
                let _ = SetFocus(Some(hwnd));
                if let Some(shared) = shared
                    && message == WM_MBUTTONDOWN
                {
                    let (x, y) = shared.point(halves(lparam.0));
                    let button = Button::MiddleDown;
                    shared.push(Input::PointerButton { x, y, button });
                } else if let Some(shared) = shared
                    && message == WM_LBUTTONDOWN
                {
                    // Until it comes up, also outside the area.
                    SetCapture(hwnd);
                    let at = halves(lparam.0);
                    let size = (
                        GetSystemMetrics(SM_CXDOUBLECLK),
                        GetSystemMetrics(SM_CYDOUBLECLK),
                    );
                    let (time, within) = (GetMessageTime() as u32, GetDoubleClickTime());
                    let click = Click::after(shared.click.get(), time, at, within, size);
                    shared.click.set(Some(click));
                    shared.held_at.set(Some(at));
                    let (area, bar) = (client_size(hwnd), scrollbar(shared.frame.borrow().scale));
                    let (x, y) = shared.point(at);
                    let press = Press {
                        clicks: click.count,
                        shift: wparam.0 & SHIFT != 0,
                    };
                    shared.push(Input::PointerButton {
                        x,
                        y,
                        button: Button::Down(press),
                    });
                    // Held beside the thumb of a scrollbar, the page goes on.
                    if is_on_bar(at, area, bar) {
                        shared.repeats.set(true);
                        SetTimer(Some(hwnd), PAST_EDGE_TIMER, PAST_EDGE_PACE, None);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if let Some(shared) = shared {
                    if let Some(at) = shared.held_at.take()
                        && shared.repeats.get()
                    {
                        // Where it was last, which the timer may not have said yet.
                        let (x, y) = shared.point(at);
                        shared.push(Input::PointerMoved { x, y, held: true });
                    }
                    let (x, y) = shared.point(halves(lparam.0));
                    let control = wparam.0 & CONTROL != 0;
                    let button = Button::Up { control };
                    shared.push(Input::PointerButton { x, y, button });
                    shared.repeats.set(false);
                }
                let _ = KillTimer(Some(hwnd), PAST_EDGE_TIMER);
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            WM_MBUTTONUP => {
                if let Some(shared) = shared {
                    let (x, y) = shared.point(halves(lparam.0));
                    let button = Button::MiddleUp;
                    shared.push(Input::PointerButton { x, y, button });
                }
                LRESULT(0)
            }
            // Windows sends it once the right button comes up.
            WM_CONTEXTMENU => {
                if let Some(shared) = shared
                    && shared.held_at.get().is_none()
                {
                    let at = halves(lparam.0);
                    let at = (at != (-1, -1)).then(|| shared.point(on_area(hwnd, at)));
                    shared.push(Input::Menu { at });
                }
                LRESULT(0)
            }
            // Another window took the pointer, or it was given up: nobody hears of the button
            // coming up.
            WM_CAPTURECHANGED => {
                if let Some(shared) = shared
                    && let Some(at) = shared.held_at.take()
                {
                    let _ = KillTimer(Some(hwnd), PAST_EDGE_TIMER);
                    shared.repeats.set(false);
                    let (x, y) = shared.point(at);
                    shared.push(Input::PointerMoved { x, y, held: false });
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == PAST_EDGE_TIMER => {
                if let Some(shared) = shared
                    && let Some(at) = shared.held_at.get()
                {
                    let (x, y) = shared.point(at);
                    shared.push(Input::PointerMoved { x, y, held: true });
                }
                LRESULT(0)
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                if let Some(shared) = shared {
                    let gained = message == WM_SETFOCUS;
                    // The window that takes the keyboard; none in another program.
                    let next = HWND(wparam.0 as *mut _);
                    shared.left_with_focus.set(
                        !gained
                            && (next.is_invalid()
                                || GetAncestor(next, GA_ROOT) != GetAncestor(hwnd, GA_ROOT)),
                    );
                    shared.focused.set(gained);
                    shared.half.set(None);
                    shared.push(Input::Focus(gained));
                    if gained {
                        (shared.listener.focused)();
                    }
                }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let held = |code: u16| GetKeyState(code.into()) < 0;
                let modifiers = Modifiers {
                    shift: held(VK_SHIFT.0),
                    control: held(VK_CONTROL.0),
                    alt: held(VK_MENU.0),
                };
                let code = wparam.0 as u32;
                if let Some(shared) = shared {
                    let repeats = lparam.0 & (1 << 30) != 0;
                    if (shared.listener.shortcut)(code, modifiers, repeats) {
                        return LRESULT(0);
                    }
                    // Left to Windows, F10 would go on to the window's own menu.
                    if code == u32::from(VK_F10.0) && modifiers.shift {
                        if !repeats {
                            shared.push(Input::Menu { at: None });
                        }
                        return LRESULT(0);
                    }
                    match key(code) {
                        Some(key) if copies(key, modifiers) => {
                            if !repeats {
                                shared.push(Input::Copy);
                            }
                        }
                        Some(key) => shared.push(Input::Key { key, modifiers }),
                        None => {}
                    }
                }
                // Windows' own keys with Alt, such as Alt+F4.
                if message == WM_SYSKEYDOWN {
                    return DefWindowProcW(hwnd, message, wparam, lparam);
                }
                LRESULT(0)
            }
            WM_KEYUP if wparam.0 == usize::from(VK_APPS.0) => {
                if let Some(shared) = shared {
                    shared.push(Input::Menu { at: None });
                }
                LRESULT(0)
            }
            WM_CHAR => {
                if let Some(shared) = shared {
                    shared.typed(wparam.0 as u16);
                }
                LRESULT(0)
            }
            // Alt+Space opens the window's menu; other letters with Alt would beep.
            WM_SYSCHAR if wparam.0 != usize::from(b' ') => LRESULT(0),
            WM_MOUSEMOVE => {
                if let Some(shared) = shared {
                    let at = halves(lparam.0);
                    if wparam.0 & MAIN_BUTTON == 0 && shared.held_at.get().is_some() {
                        // It came up unheard. This ends the drag, as below.
                        let _ = ReleaseCapture();
                    }
                    let last = shared.held_at.get();
                    if last == Some(at) {
                        // Windows also tells of a pointer that stayed where it was.
                        return LRESULT(0);
                    }
                    let held = last.is_some();
                    let (size, bar) = (client_size(hwnd), scrollbar(shared.frame.borrow().scale));
                    let is_past = held && is_past_edge(at, size, bar);
                    if held {
                        shared.held_at.set(Some(at));
                    }
                    // There, and on scrollbars, the timer sets the pace, not the hand.
                    if shared.repeats.replace(is_past) != is_past {
                        if is_past {
                            SetTimer(Some(hwnd), PAST_EDGE_TIMER, PAST_EDGE_PACE, None);
                        } else {
                            let _ = KillTimer(Some(hwnd), PAST_EDGE_TIMER);
                        }
                    }
                    if !is_past {
                        let (x, y) = shared.point(at);
                        shared.push(Input::PointerMoved { x, y, held });
                    }
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let (keys, turned) = halves(wparam.0 as isize);
                // With Ctrl the wheel zooms: the browser's Ctrl and plus or minus.
                const PLUS: u32 = 0xBB;
                const MINUS: u32 = 0xBD;
                let is_sideways = message == WM_MOUSEHWHEEL;
                if let Some(shared) = shared
                    && keys as usize & CONTROL != 0
                {
                    if is_sideways {
                        return LRESULT(0);
                    }
                    let control = Modifiers {
                        control: true,
                        ..Modifiers::default()
                    };
                    let (steps, rest) = zoom_steps(shared.zoom_turn.get(), turned);
                    shared.zoom_turn.set(rest);
                    let key = if steps > 0 { PLUS } else { MINUS };
                    for _ in 0..steps.abs() {
                        (shared.listener.shortcut)(key, control, false);
                    }
                } else if let Some(shared) = shared {
                    shared.zoom_turn.set(0);
                    // Shift turns the wheel sideways, as in other browsers.
                    let across = is_sideways || keys as usize & SHIFT != 0;
                    let setting = if across {
                        SPI_GETWHEELSCROLLCHARS
                    } else {
                        SPI_GETWHEELSCROLLLINES
                    };
                    let mut lines = 3u32;
                    let _ = SystemParametersInfoW(
                        setting,
                        0,
                        Some((&raw mut lines).cast()),
                        Default::default(),
                    );
                    let mut client = RECT::default();
                    let _ = GetClientRect(hwnd, &mut client);
                    let (scale, zoom) = {
                        let frame = shared.frame.borrow();
                        (frame.scale as f32, frame.zoom as f32)
                    };
                    let side = if across { client.right } else { client.bottom };
                    let turned = f32::from(turned) / 120.0;
                    // As far on the screen at every zoom.
                    let by = turned * notch(lines, side as f32 / scale) / zoom;
                    // The box there scrolls, also if the page has scrolled below the pointer
                    // since it last moved. A drag says itself where it is.
                    if shared.held_at.get().is_none() {
                        let (x, y) = shared.point(on_area(hwnd, halves(lparam.0)));
                        let held = false;
                        shared.push(Input::PointerMoved { x, y, held });
                    }
                    // Away from the hand is up or left, but a wheel that turns sideways
                    // counts to the right.
                    shared.push(match (is_sideways, across) {
                        (true, _) => Input::Wheel { x: by, y: 0.0 },
                        (false, true) => Input::Wheel { x: -by, y: 0.0 },
                        (false, false) => Input::Wheel { x: 0.0, y: -by },
                    });
                }
                LRESULT(0)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_follows_windows_setting() {
        assert_eq!(notch(3, 500.0), 100.0);
        assert_eq!(notch(0, 500.0), 0.0);
        // "One screen at a time".
        assert_eq!(notch(u32::MAX, 800.0), 700.0);
    }

    #[test]
    fn past_the_edge_starts_where_a_scrollbar_can_be() {
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(scrollbar), [15, 19, 23, 30]);
        let past = |x, y| is_past_edge((x, y), (400, 300), 15);
        assert!(!past(1, 1) && !past(384, 284));
        assert!(past(0, 100) && past(100, 0) && past(385, 100) && past(100, 285));
        assert!(past(-50, 100) && past(100, 900));
        let on_bar = |x, y| is_on_bar((x, y), (400, 300), 15);
        assert!(on_bar(385, 0) && on_bar(0, 285) && !on_bar(0, 0) && !on_bar(384, 284));
    }

    #[test]
    fn quick_clicks_at_one_point_are_counted_up_to_three() {
        let press = |last, time, at| Click::after(last, time, at, 500, (4, 4));
        let first = press(None, u32::MAX - 100, (10, 10));
        // The clock started again in between.
        let second = press(Some(first), 300, (12, 9));
        let third = press(Some(second), 800, (12, 9));
        let fourth = press(Some(third), 900, (12, 9));
        let counts = [first, second, third, fourth].map(|click| click.count);
        assert_eq!(counts, [1, 2, 3, 3]);
        // Too late, or too far away.
        assert_eq!(press(Some(second), 801, (12, 9)).count, 1);
        assert_eq!(press(Some(second), 400, (15, 9)).count, 1);
        assert_eq!(press(Some(second), 400, (12, 6)).count, 1);
    }

    #[test]
    fn small_turns_of_the_wheel_add_up_to_one_zoom_step() {
        assert_eq!(zoom_steps(0, 120), (1, 0));
        assert_eq!(zoom_steps(0, -240), (-2, 0));
        let turned = |turns: &[i16]| {
            turns.iter().fold((0, 0), |(steps, rest), &turned| {
                let (more, rest) = zoom_steps(rest, turned);
                (steps + more, rest)
            })
        };
        assert_eq!(turned(&[40, 40, 0, 30]), (0, 110));
        assert_eq!(turned(&[40, 40, 0, 30, 15]), (1, 5));
        // Turned back, it does not have to undo what was left first.
        assert_eq!(turned(&[100, -60, -60]), (-1, 0));
    }

    #[test]
    fn keys_are_named_by_what_they_do() {
        assert_eq!(key(0x22), Some(Key::PageDown));
        assert_eq!(key(0x20), Some(Key::Character(' ')));
        assert_eq!(key(u32::from(b'A')), Some(Key::Character('a')));
        // Shift, Ctrl, Alt and F9 alone are nothing to a page.
        for code in [0x10, 0x11, 0x12, 0x78] {
            assert_eq!(key(code), None, "{code:#x}");
        }
    }
}
