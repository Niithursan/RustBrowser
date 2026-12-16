//! The page area of an own-engine tab: a child window of the browser window
//! that the browser paints the page's picture into. It is placed, shown,
//! hidden and stacked like a WebView2 view's host window, so window layout and
//! the tab-switch handover treat both alike.
//!
//! It shows only the browser's own copy of a picture (converted once more into
//! its own buffer here); nothing the page process can reach is ever painted.
//! When a page stops, it shows the browser's own stopped page instead: text
//! the browser chose, in the theme's colours, with nothing from the page.
//!
//! It takes the keyboard when it is clicked or its tab is selected. Every key
//! is offered to the browser's shortcuts first ([`Listener::shortcut`]); the
//! others, typed text, the wheel, pointer moves and clicks wait here as [`Input`] until
//! the tab takes them ([`PageAreaWindow::take_input`]). The window procedure
//! itself never calls into the tab, as Windows also calls it in the middle of
//! the browser's own calls.
use page_bridge::{
    host::Picture,
    message::{Key, Modifiers},
};
use std::{
    cell::{Cell, RefCell},
    sync::{Arc, OnceLock},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CLEARTYPE_QUALITY,
            CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS,
            DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, DeleteObject, DrawTextW, EndPaint, FF_SWISS,
            FillRect, HDC, InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SelectObject,
            SetBkMode, SetDIBitsToDevice, SetTextColor, TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetFocus, GetKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW, ReleaseCapture,
                SetCapture, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GWLP_USERDATA,
                GetAncestor, GetClientRect, GetParent, GetWindowLongPtrW, IDC_ARROW, LoadCursorW,
                RegisterClassExW, SPI_GETWHEELSCROLLLINES, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE,
                SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
                WINDOW_EX_STYLE, WM_CHAR, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT,
                WM_RBUTTONDOWN, WM_SETFOCUS, WM_SYSCHAR, WM_SYSKEYDOWN, WNDCLASSEXW, WS_CHILD,
                WS_CLIPSIBLINGS, WS_POPUP,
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
    PointerMoved {
        x: f32,
        y: f32,
    },
    /// How far down the page the turn asks to go.
    Wheel {
        y: f32,
    },
    /// The main button went down, or came up, at this point.
    PointerButton {
        x: f32,
        y: f32,
        pressed: bool,
    },
    Focus(bool),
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
}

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

    /// The point a mouse message names, in CSS pixels.
    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        let (x, y) = halves(lparam.0);
        let scale = self.frame.borrow().scale as f32;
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

/// How far one notch of the wheel asks to go, in CSS pixels, in an area `height`
/// CSS pixels tall: Windows' setting in lines (3 unless changed, 100 pixels as
/// in other browsers), or a screen at a time.
fn notch(lines: u32, height: f32) -> f32 {
    if lines == u32::MAX {
        height * 0.875
    } else {
        lines.min(100) as f32 * 100.0 / 3.0
    }
}

/// The signed halves of a message's parameter.
fn halves(value: isize) -> (i16, i16) {
    (value as i16, (value >> 16) as i16)
}

/// What the window shows: the latest picture in Windows' pixel order, or the
/// stopped page.
struct Frame {
    width: u32,
    height: u32,
    /// BGRX, four bytes a pixel, row by row from the top-left corner.
    pixels: Vec<u8>,
    stopped: Option<Stopped>,
    /// The picture is shown dimmed: its page is not answering.
    dimmed: bool,
    /// The page's background, around a picture smaller than the area.
    background: COLORREF,
    /// The theme's surface and text colours, for the stopped page.
    surface: COLORREF,
    text: COLORREF,
    /// Screen pixels per logical pixel.
    scale: f64,
}

/// The browser's stopped page, as UTF-16 for drawing.
struct Stopped {
    heading: Vec<u16>,
    sentence: Vec<u16>,
    hint: Vec<u16>,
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
            stopped: None,
            dimmed: false,
            background: BACKGROUND,
            surface: BACKGROUND,
            text: COLORREF(0),
            scale: 1.0,
        });
        let shared = Box::new(Shared {
            frame,
            input: RefCell::new(Vec::new()),
            listener,
            focused: Cell::new(false),
            left_with_focus: Cell::new(false),
            half: Cell::new(None),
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
        // SAFETY: shows or hides this thread's own window without activating it.
        unsafe {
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
            frame.stopped = None;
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

    /// Shows the browser's stopped page: `heading`, the `sentence` for the
    /// cause and a `hint` on what to do, in place of any picture.
    pub fn show_stopped(&self, heading: &str, sentence: &str, hint: &str) {
        {
            let mut frame = self.shared.frame.borrow_mut();
            frame.pixels = Vec::new();
            frame.width = 0;
            frame.height = 0;
            let wide = |text: &str| text.encode_utf16().collect();
            frame.dimmed = false;
            frame.stopped = Some(Stopped {
                heading: wide(heading),
                sentence: wide(sentence),
                hint: wide(hint),
            });
        }
        self.repaint();
    }

    /// Shows nothing until the next picture: a page starting again.
    pub fn clear(&self) {
        {
            let mut frame = self.shared.frame.borrow_mut();
            frame.pixels = Vec::new();
            frame.width = 0;
            frame.height = 0;
            frame.stopped = None;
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

    /// The theme's surface and text colours, which the stopped page is drawn in.
    pub fn set_colours(&self, surface: [u8; 3], text: [u8; 3]) {
        {
            let mut frame = self.shared.frame.borrow_mut();
            frame.surface = colour(surface);
            frame.text = colour(text);
        }
        self.repaint();
    }

    /// Screen pixels per logical pixel, for input and the stopped page's text.
    pub fn set_scale(&self, scale: f64) {
        self.shared.frame.borrow_mut().scale = scale;
    }

    fn repaint(&self) {
        // SAFETY: asks Windows to repaint this thread's own window later.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// The cause sentence of the stopped page shown, for tests.
    #[cfg(test)]
    pub fn shown_stopped(&self) -> Option<String> {
        let frame = self.shared.frame.borrow();
        let stopped = frame.stopped.as_ref()?;
        Some(String::from_utf16_lossy(&stopped.sentence))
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
    // of the window that takes focus, and a setting written to a local.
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
                if let Some(frame) = &frame
                    && let Some(stopped) = &frame.stopped
                {
                    paint_stopped(dc, client, frame, stopped);
                    let _ = EndPaint(hwnd, &paint);
                    return LRESULT(0);
                }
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
                    && message == WM_LBUTTONDOWN
                {
                    // Until it comes up, also outside the area.
                    SetCapture(hwnd);
                    let (x, y) = shared.point(lparam);
                    shared.push(Input::PointerButton {
                        x,
                        y,
                        pressed: true,
                    });
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                if let Some(shared) = shared {
                    let (x, y) = shared.point(lparam);
                    shared.push(Input::PointerButton {
                        x,
                        y,
                        pressed: false,
                    });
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
                    if let Some(key) = key(code) {
                        shared.push(Input::Key { key, modifiers });
                    }
                }
                // Windows' own keys with Alt, such as Alt+F4.
                if message == WM_SYSKEYDOWN {
                    return DefWindowProcW(hwnd, message, wparam, lparam);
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
                    let (x, y) = shared.point(lparam);
                    shared.push(Input::PointerMoved { x, y });
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let (keys, turned) = halves(wparam.0 as isize);
                // With Ctrl the wheel zooms: the browser's Ctrl and plus or minus.
                const CONTROL: i16 = 0x0008;
                const PLUS: u32 = 0xBB;
                const MINUS: u32 = 0xBD;
                if let Some(shared) = shared
                    && keys & CONTROL != 0
                {
                    let control = Modifiers {
                        control: true,
                        ..Modifiers::default()
                    };
                    let key = if turned > 0 { PLUS } else { MINUS };
                    (shared.listener.shortcut)(key, control, false);
                } else if let Some(shared) = shared {
                    let mut lines = 3u32;
                    let _ = SystemParametersInfoW(
                        SPI_GETWHEELSCROLLLINES,
                        0,
                        Some((&raw mut lines).cast()),
                        Default::default(),
                    );
                    let mut client = RECT::default();
                    let _ = GetClientRect(hwnd, &mut client);
                    let height = client.bottom as f32 / shared.frame.borrow().scale as f32;
                    shared.push(Input::Wheel {
                        y: f32::from(turned) / -120.0 * notch(lines, height),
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

/// Paints the stopped page: the theme's surface, then the heading, the cause
/// and the hint, left-aligned in one column from about a fifth of the way down.
///
/// # Safety
/// `dc` is the device context `BeginPaint` returned for the window painted.
unsafe fn paint_stopped(dc: HDC, client: RECT, frame: &Frame, stopped: &Stopped) {
    let pixels = |logical: f64| (logical * frame.scale).round() as i32;
    // SAFETY: draws into `dc` with GDI objects made here and freed before
    // returning; the font selected in is put back first.
    unsafe {
        let brush = CreateSolidBrush(frame.surface);
        FillRect(dc, &client, brush);
        let _ = DeleteObject(brush.into());
        SetBkMode(dc, TRANSPARENT);

        let margin = pixels(48.0);
        let left = client.left + margin;
        let right = (left + pixels(560.0))
            .min(client.right - margin)
            .max(left + 1);
        let mut top = (client.bottom / 5).max(margin);
        let muted = mix(frame.text, frame.surface, 0.35);
        for (text, size, weight, colour, gap) in [
            (&stopped.heading, 22.0, 600, frame.text, 12.0),
            (&stopped.sentence, 15.0, 400, frame.text, 8.0),
            (&stopped.hint, 13.0, 400, muted, 0.0),
        ] {
            let font = CreateFontW(
                -pixels(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                FF_SWISS.0 as u32,
                w!("Segoe UI"),
            );
            let previous = SelectObject(dc, font.into());
            SetTextColor(dc, colour);
            let mut text = text.clone();
            let mut area = RECT {
                left,
                top,
                right,
                bottom: client.bottom,
            };
            let format = DT_WORDBREAK | DT_NOPREFIX;
            DrawTextW(dc, &mut text, &mut area, format | DT_CALCRECT);
            let height = area.bottom - area.top;
            area.right = right;
            DrawTextW(dc, &mut text, &mut area, format);
            SelectObject(dc, previous);
            let _ = DeleteObject(font.into());
            top += height + pixels(gap);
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
