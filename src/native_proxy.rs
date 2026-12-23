//! Asks Windows for the proxy that this person's websites go through.
use rust_browser::own_place::Proxy;
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, GlobalFree, HGLOBAL},
        Networking::WinHttp::{
            WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WinHttpGetIEProxyConfigForCurrentUser,
        },
    },
    core::PWSTR,
};

/// What the proxy settings of Windows say now.
pub fn read() -> Proxy {
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    // SAFETY: `config` is a valid structure for the call to fill, and lives until it
    // returns.
    let answer = unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) };
    // SAFETY: Windows allocated the texts for the caller to free, and nothing else uses them.
    unsafe { judge(answer.map(|()| config)) }
}

/// Takes the texts in the answer over and frees them. That networks may announce a proxy
/// ("Automatically detect settings") is on by default and counts as none (decision record
/// 0009). That some sites are excepted does not matter, because the own engine cannot tell
/// what the person relies on the proxy for.
///
/// # Safety
/// As for [`take`], for each text in the answer.
unsafe fn judge(answer: windows::core::Result<WINHTTP_CURRENT_USER_IE_PROXY_CONFIG>) -> Proxy {
    let config = match answer {
        Ok(config) => config,
        // There are no such settings.
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Proxy::None,
        Err(_) => return Proxy::Unknown,
    };
    // SAFETY: the caller promises it for each of them, and each is taken once.
    let (script, proxy, _) = unsafe {
        (
            take(config.lpszAutoConfigUrl),
            take(config.lpszProxy),
            take(config.lpszProxyBypass),
        )
    };
    if script || proxy {
        Proxy::Set
    } else {
        Proxy::None
    }
}

/// Whether there is any text here, which is freed.
///
/// # Safety
/// `text` is null, or a text that ends with a zero, was allocated with `GlobalAlloc` and is
/// not used by anyone afterwards.
unsafe fn take(text: PWSTR) -> bool {
    if text.is_null() {
        return false;
    }
    // SAFETY: the caller promises a text that can be read up to its zero, then freed.
    unsafe {
        let is_set = *text.0 != 0;
        let _ = GlobalFree(Some(HGLOBAL(text.0.cast())));
        is_set
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        Win32::{
            Foundation::{ERROR_NOT_ENOUGH_MEMORY, WIN32_ERROR},
            System::Memory::{GMEM_FIXED, GlobalAlloc},
        },
        core::Error,
    };

    /// A text as Windows gives it: for whoever asked to free.
    fn text(text: Option<&str>) -> PWSTR {
        let Some(text) = text else {
            return PWSTR::null();
        };
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        // SAFETY: the new memory has room for all of `wide`, which is copied into it.
        unsafe {
            let memory = GlobalAlloc(GMEM_FIXED, wide.len() * 2)
                .unwrap()
                .0
                .cast::<u16>();
            std::ptr::copy_nonoverlapping(wide.as_ptr(), memory, wide.len());
            PWSTR(memory)
        }
    }

    #[test]
    fn a_proxy_or_a_script_counts_and_detection_alone_does_not() {
        let proxy = Some("127.0.0.1:9");
        let script = Some("http://proxy.example/a.pac");
        for (detect, given_proxy, except, given_script, expected) in [
            (false, None, None, None, Proxy::None),
            (true, None, None, None, Proxy::None),
            (false, Some(""), Some(""), Some(""), Proxy::None),
            (false, None, Some("*.example"), None, Proxy::None),
            (false, proxy, None, None, Proxy::Set),
            (false, proxy, Some("*.example"), None, Proxy::Set),
            (false, None, None, script, Proxy::Set),
            (true, None, None, script, Proxy::Set),
        ] {
            let answer = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG {
                fAutoDetect: detect.into(),
                lpszAutoConfigUrl: text(given_script),
                lpszProxy: text(given_proxy),
                lpszProxyBypass: text(except),
            };
            let said = (detect, given_proxy, except, given_script);
            // SAFETY: `text` allocated them all, and nothing else has them.
            assert_eq!(unsafe { judge(Ok(answer)) }, expected, "{said:?}");
        }
    }

    #[test]
    fn settings_that_cannot_be_read_are_not_taken_for_none() {
        // SAFETY: there are no texts.
        let failed = |error: WIN32_ERROR| unsafe { judge(Err(Error::from(error.to_hresult()))) };
        assert_eq!(failed(ERROR_NOT_ENOUGH_MEMORY), Proxy::Unknown);
        assert_eq!(failed(ERROR_FILE_NOT_FOUND), Proxy::None);
    }

    /// Changes nothing: whoever runs it sets the proxy or the script before.
    #[test]
    #[ignore = "Needs a proxy or a proxy script set in Windows"]
    fn the_proxy_of_this_computer_is_seen() {
        assert_eq!(read(), Proxy::Set);
    }

    #[test]
    fn this_computer_tells_its_settings() {
        assert_ne!(read(), Proxy::Unknown);
    }
}
