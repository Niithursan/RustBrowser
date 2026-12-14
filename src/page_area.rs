//! The page area of an own-engine tab: a child window of the browser window
//! that the browser paints the page's picture into. It is placed, shown,
//! hidden and stacked like a WebView2 view's host window, so window layout and
//! the tab-switch handover treat both alike.
//!
//! It shows only the browser's own copy of a picture (converted once more into
//! its own buffer here); nothing the page process can reach is ever painted.
use page_bridge::host::Picture;
use std::{cell::RefCell, sync::OnceLock};
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CreateSolidBrush, DIB_RGB_COLORS,
            DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT, SetDIBitsToDevice,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
                GetParent, GetWindowLongPtrW, IDC_ARROW, LoadCursorW, RegisterClassExW, SW_HIDE,
                SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
                ShowWindow, WINDOW_EX_STYLE, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
                WM_NCDESTROY, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS,
                WS_POPUP,
            },
        },
    },
    core::{PCWSTR, w},
};

const CLASS: PCWSTR = w!("RustBrowserPageArea");

/// What the window shows: the latest picture in Windows' pixel order.
struct Frame {
    width: u32,
    height: u32,
    /// BGRX, four bytes a pixel, row by row from the top-left corner.
    pixels: Vec<u8>,
}

/// The colour around a picture smaller than the area, until a page reports
/// its own background.
const BACKGROUND: COLORREF = COLORREF(0x00FF_FFFF);

pub struct PageAreaWindow {
    hwnd: HWND,
    /// Read by the window procedure while painting; it lives until after the
    /// window is destroyed (see `Drop`).
    frame: Box<RefCell<Frame>>,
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
    pub fn new(parent: Option<HWND>) -> Result<PageAreaWindow, String> {
        let instance = register()?;
        let frame = Box::new(RefCell::new(Frame {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        }));
        let style = match parent {
            Some(_) => WS_CHILD | WS_CLIPSIBLINGS,
            None => WS_POPUP,
        };
        // SAFETY: creates a window of the class registered above, owned by this
        // thread; `frame` outlives it (see `Drop`), so the pointer stored for the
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
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &*frame as *const RefCell<Frame> as isize,
            );
            hwnd
        };
        Ok(PageAreaWindow { hwnd, frame })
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

    /// Gives the keyboard to the browser window, which keeps its shortcuts.
    pub fn focus(&self) -> windows::core::Result<()> {
        // SAFETY: moves focus to this thread's own parent window.
        unsafe {
            if let Ok(parent) = GetParent(self.hwnd) {
                SetFocus(Some(parent))?;
            }
        }
        Ok(())
    }

    /// Shows `picture` from its top-left corner.
    pub fn show(&self, picture: &Picture) {
        {
            let mut frame = self.frame.borrow_mut();
            frame.width = picture.width;
            frame.height = picture.height;
            frame.pixels.clear();
            frame.pixels.reserve(picture.pixels.len());
            for [red, green, blue, _] in picture.pixels.as_chunks::<4>().0 {
                frame.pixels.extend_from_slice(&[*blue, *green, *red, 0]);
            }
        }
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

    /// The pixel last shown at (`x`, `y`) as RGB, for tests.
    #[cfg(test)]
    pub fn shown_pixel(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        let frame = self.frame.borrow();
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
        // pointer to `frame` before `frame` itself is dropped after this.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Paints the frame, filling what it does not cover with the background.
///
/// # Safety
/// Called by Windows for windows of `CLASS` on the thread that owns them;
/// `GWLP_USERDATA` holds a live `RefCell<Frame>` or zero.
unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: see the function's contract; every call below acts on `hwnd`,
    // this thread's own window, or GDI objects made and freed here.
    unsafe {
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let frame = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Frame>;
                let (width, height) = match frame.as_ref().and_then(|f| f.try_borrow().ok()) {
                    Some(frame) if !frame.pixels.is_empty() => {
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
                            frame.pixels.as_ptr().cast(),
                            &info,
                            DIB_RGB_COLORS,
                        );
                        (frame.width as i32, frame.height as i32)
                    }
                    _ => (0, 0),
                };
                let brush = CreateSolidBrush(BACKGROUND);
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
            // A press on the page gives the keyboard to the browser window, as
            // the page area takes no keys itself yet.
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = SetFocus(Some(parent));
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
