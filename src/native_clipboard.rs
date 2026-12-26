//! Plain-text clipboard for the address-field menu, the own engine's copied text and link
//! addresses. Only CF_UNICODETEXT is read or
//! written; anything else on the clipboard is ignored. Reads are bounded.
//!
//! Test builds use an in-memory clipboard so fixtures never touch the user's, but for the
//! one test that says so ([`KeptClipboard`]).

/// Longest clipboard text read (characters); the caller cuts it further.
const MAX_READ: usize = 1 << 20;

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_CLIPBOARD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// The one test that is about Windows' own clipboard sets this.
    pub(crate) static USE_REAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

type Failed = Box<dyn std::error::Error>;

pub fn write_text(text: &str) -> Result<(), Failed> {
    #[cfg(test)]
    if !USE_REAL.get() {
        TEST_CLIPBOARD.with(|clip| *clip.borrow_mut() = text.to_string());
        return Ok(());
    }
    system::write_text(text)
}

/// Text that a page process gave. It is not trusted: only tabs and line feeds are left of
/// its control characters. Lines end as Windows programs expect. If nothing is left, the
/// clipboard keeps what it had.
pub fn write_page_text(text: &str) -> Result<(), Failed> {
    let text = plain(text);
    if text.is_empty() {
        return Ok(());
    }
    write_text(&text)
}

fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '\n' => plain.push_str("\r\n"),
            '\t' => plain.push('\t'),
            letter if letter.is_control() => {}
            letter => plain.push(letter),
        }
    }
    plain
}

pub fn read_text() -> Result<String, Failed> {
    #[cfg(test)]
    if !USE_REAL.get() {
        return Ok(TEST_CLIPBOARD.with(|clip| clip.borrow().chars().take(MAX_READ).collect()));
    }
    system::read_text()
}

/// Windows' clipboard, which all programs share.
mod system {
    use super::{Failed, MAX_READ};
    use windows::Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
                OpenClipboard, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
    };

    /// Whether nothing would be lost if only its text were put back.
    #[cfg(test)]
    pub(super) fn holds_only_text() -> Result<bool, Failed> {
        use windows::Win32::System::{
            DataExchange::EnumClipboardFormats,
            Ole::{CF_LOCALE, CF_OEMTEXT, CF_TEXT},
        };
        let text =
            [CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE].map(|format| u32::from(format.0));
        let _open = Open::new()?;
        let mut format = 0;
        loop {
            // SAFETY: the clipboard is open; 0 asks for the first format.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 || !text.contains(&format) {
                return Ok(format == 0);
            }
        }
    }

    /// Holds the clipboard open and closes it once.
    struct Open;
    impl Open {
        fn new() -> Result<Self, Failed> {
            // Another program may hold it briefly; try a few times.
            for _ in 0..10 {
                // SAFETY: no owner window; closed by Drop.
                if unsafe { OpenClipboard(None) }.is_ok() {
                    return Ok(Self);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err("The clipboard is in use by another program.".into())
        }
    }
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: the clipboard was opened by `Open::new`.
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    pub(super) fn write_text(text: &str) -> Result<(), Failed> {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let _open = Open::new()?;
        // SAFETY: the allocation is sized for `wide`, locked only while copying, and
        // owned by the clipboard after SetClipboardData succeeds (freed otherwise).
        unsafe {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
            let target = GlobalLock(memory) as *mut u16;
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err("Clipboard memory could not be locked.".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
            let _ = GlobalUnlock(memory);
            if SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))).is_err() {
                let _ = GlobalFree(Some(memory));
                return Err("Text could not be put on the clipboard.".into());
            }
        }
        Ok(())
    }

    pub(super) fn read_text() -> Result<String, Failed> {
        let _open = Open::new()?;
        // SAFETY: the clipboard owns the handle; it is locked only while copying, and
        // reading stops at the first NUL or at the allocation's size.
        unsafe {
            if IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)).is_err() {
                return Ok(String::new());
            }
            let handle = GetClipboardData(u32::from(CF_UNICODETEXT.0))?;
            let memory = HGLOBAL(handle.0);
            let size = GlobalSize(memory) / 2;
            let source = GlobalLock(memory) as *const u16;
            if source.is_null() {
                return Ok(String::new());
            }
            let units = std::slice::from_raw_parts(source, size.min(MAX_READ));
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(memory);
            Ok(text)
        }
    }
}

/// Keeps the text on Windows' clipboard for a test that uses it, and puts it back.
#[cfg(test)]
pub(crate) struct KeptClipboard(String);

#[cfg(test)]
impl KeptClipboard {
    /// Refused if there is something else on it, which would be lost.
    pub(crate) fn new() -> Result<KeptClipboard, Failed> {
        if !system::holds_only_text()? {
            return Err("The clipboard holds more than plain text, which this test would lose: copy some plain text first.".into());
        }
        let text = system::read_text()?;
        if text.encode_utf16().count() >= MAX_READ {
            return Err("The text on the clipboard is too long for this test to keep.".into());
        }
        USE_REAL.set(true);
        Ok(KeptClipboard(text))
    }
}

#[cfg(test)]
impl Drop for KeptClipboard {
    fn drop(&mut self) {
        let _ = write_text(&self.0);
        USE_REAL.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pages_text_reaches_the_clipboard_without_control_characters() {
        write_page_text("a\tb\n\0c\u{1b}[31m\r\u{7f}\u{85}\u{9b}d é\n").unwrap();
        assert_eq!(read_text().unwrap(), "a\tb\r\nc[31md é\r\n");
        write_page_text("\0\u{1}").unwrap();
        assert_eq!(read_text().unwrap(), "a\tb\r\nc[31md é\r\n");
    }
}
