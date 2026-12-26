//! Keeps the pages that a person opens, for a site that wants no programs. The window is
//! an ordinary browser: WebView2 loads the page as it always does, and what it received is
//! kept.

use super::browser::{Browser, Result, Use, text};
use super::record::{profile, settle};
use crate::folder::{Folder, Got, SavedPage, kept_headers};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_2, ICoreWebView2HttpResponseHeaders,
};
use webview2_com::{
    WebResourceResponseReceivedEventHandler, WebResourceResponseViewGetContentCompletedHandler,
    take_pwstr,
};
use windows::Win32::System::Com::IStream;
use windows::core::{BOOL, HSTRING, Interface, PWSTR};

/// How long a page's last files may take after it says that it has loaded.
const LAST_FILES: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Received {
    files: RefCell<Vec<Got>>,
    /// Answers whose contents are still being handed over.
    waiting: Cell<usize>,
    failed: RefCell<Vec<String>>,
}

/// Shows a list of these pages. The person opens each; it is kept, and `then` is called.
/// Ends when all are there, or the person closes the window.
pub fn by_hand(
    pages: &[(Folder, String)],
    day: &str,
    slot: &str,
    mut then: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    let mut browser = Browser::open(&profile(slot), Use::Person)?;
    browser.call("Network.enable", &json!({}))?;
    browser.call("Network.setCacheDisabled", &json!({"cacheDisabled": true}))?;
    let received = Rc::new(Received::default());
    listen(&browser, &received).map_err(text)?;
    let mut done = vec![false; pages.len()];
    show_list(&browser, pages, &done)?;
    while done.contains(&false) && !browser.is_closed() {
        browser.wait(Duration::from_millis(50));
        if browser.take_loaded() != Some(true) {
            continue;
        }
        let shown: String =
            serde_json::from_str(&browser.ask("location.href")?).map_err(|e| e.to_string())?;
        let shown = shown.split('#').next().unwrap_or_default();
        let Some(number) = pages.iter().position(|(_, address)| address == shown) else {
            // On the way to a page, or the list.
            received.files.borrow_mut().clear();
            continue;
        };
        browser.set_title("Saved pages: keeping this page, please wait");
        settle(&mut browser, shown)?;
        let last = received.clone();
        browser.run(LAST_FILES, || last.waiting.get() == 0);
        let failed = received.failed.take();
        if received.waiting.get() > 0 || !failed.is_empty() {
            return Err(format!("{shown}: contents did not arrive: {failed:?}"));
        }
        let mut files = received.files.take();
        // Nothing of the page before it, and each address once.
        let first = files.iter().rposition(|got| got.address == shown);
        files.drain(..first.ok_or_else(|| format!("{shown} was not received"))?);
        let mut known = Vec::new();
        files.retain(|got| {
            let new = !known.contains(&got.address);
            known.push(got.address.clone());
            new
        });
        if files[0].status != 200 {
            return Err(format!("{shown} answered {}", files[0].status));
        }
        let page = SavedPage {
            address: shown.to_owned(),
            saved: day.to_owned(),
            by_hand: true,
            files: Vec::new(),
            left_out: Vec::new(),
        };
        pages[number].0.save(page, &files)?;
        then(number)?;
        done[number] = true;
        show_list(&browser, pages, &done)?;
    }
    Ok(())
}

fn show_list(browser: &Browser, pages: &[(Folder, String)], done: &[bool]) -> Result<()> {
    let mut list = String::from(
        "<!doctype html><title>Saved pages</title>\
        <body style='font: 18px/1.6 sans-serif; max-width: 45em; margin: 3em auto'>\
        <h1>Pages to save</h1><p>Open each page below. It is kept once it has loaded, and \
        this list comes back by itself.<ul>",
    );
    for ((_, address), done) in pages.iter().zip(done) {
        // From our own list, which has no spaces or quotes in it.
        let state = if *done { "saved" } else { "to open" };
        list += &format!("<li><a href='{address}'>{address}</a> ({state})");
    }
    let count = done.iter().filter(|done| **done).count();
    browser.set_title(&format!("Saved pages: {count} of {}", done.len()));
    // SAFETY: a call on the live view, on the thread that made it. The text lives until it
    // returns.
    unsafe { browser.core().NavigateToString(&HSTRING::from(list)) }.map_err(text)
}

fn listen(browser: &Browser, received: &Rc<Received>) -> windows::core::Result<()> {
    let received = received.clone();
    let heard = WebResourceResponseReceivedEventHandler::create(Box::new(move |_, what| {
        let Some(what) = what else { return Ok(()) };
        let mut address = PWSTR::null();
        let mut status = 0;
        // SAFETY: calls on what WebView2 hands to this handler, on its own thread. Strings
        // it gives are ours to free, which `take_pwstr` does.
        let (address, response, headers) = unsafe {
            what.Request()?.Uri(&mut address)?;
            let response = what.Response()?;
            response.StatusCode(&mut status)?;
            let headers = all(&response.Headers()?)?;
            (take_pwstr(address), response, headers)
        };
        // The address after a redirect has an answer of its own.
        if !address.starts_with("https:") || (300..400).contains(&status) {
            return Ok(());
        }
        let mut headers = kept_headers(headers);
        headers.retain(|(name, _)| name != "content-encoding");
        let got = Got {
            address,
            moved_to: None,
            status: u16::try_from(status).unwrap_or_default(),
            headers,
            bytes: Vec::new(),
        };
        // Its place in the order of the answers.
        let at = received.files.borrow().len();
        let named = got.address.clone();
        received.files.borrow_mut().push(got);
        received.waiting.set(received.waiting.get() + 1);
        let into = received.clone();
        let handed = WebResourceResponseViewGetContentCompletedHandler::create(Box::new(
            move |result, contents: Option<IStream>| {
                into.waiting.set(into.waiting.get() - 1);
                let mut files = into.files.borrow_mut();
                let file = files.get_mut(at).filter(|got| got.address == named);
                match (result, file) {
                    (Ok(()), Some(file)) => {
                        file.bytes = contents.map(|stream| read(&stream)).unwrap_or_default();
                    }
                    (Err(_), Some(_)) => into.failed.borrow_mut().push(named.clone()),
                    // Of a page that was left.
                    (_, None) => {}
                }
                Ok(())
            },
        ));
        // SAFETY: as above.
        unsafe { response.GetContent(&handed) }
    }));
    // SAFETY: a call on the live view, on the thread that made it.
    unsafe {
        let core = browser.core().cast::<ICoreWebView2_2>()?;
        core.add_WebResourceResponseReceived(&heard, &mut 0)
    }
}

/// # Safety
///
/// On the thread that made the view.
unsafe fn all(
    headers: &ICoreWebView2HttpResponseHeaders,
) -> windows::core::Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    let mut more = BOOL::default();
    // SAFETY: the caller is on that thread. Strings are ours to free.
    unsafe {
        let each = headers.GetIterator()?;
        each.HasCurrentHeader(&mut more)?;
        while more.as_bool() {
            let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
            each.GetCurrentHeader(&mut name, &mut value)?;
            found.push((take_pwstr(name), take_pwstr(value)));
            each.MoveNext(&mut more)?;
        }
    }
    Ok(found)
}

fn read(stream: &IStream) -> Vec<u8> {
    let (mut all, mut piece) = (Vec::new(), vec![0u8; 64 * 1024]);
    loop {
        let mut length = 0;
        // SAFETY: at most as many bytes as `piece` has are written into it.
        let result = unsafe {
            stream.Read(
                piece.as_mut_ptr().cast(),
                piece.len() as u32,
                Some(&mut length),
            )
        };
        if result.is_err() || length == 0 {
            return all;
        }
        all.extend_from_slice(&piece[..length as usize]);
    }
}
