//! Records the layout that the system engine gives a saved page.

use super::browser::{Browser, LOADING, Result, Use, text};
use super::parts;
use crate::client::Kind;
use crate::folder::Folder;
use crate::recording::{Layout, Recording, View};
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Whether all pictures and fonts are there, and how long the page is.
const READY: &str = "[document.readyState === 'complete' && document.fonts.status === 'loaded' \
    && [...document.images].every(image => image.complete), \
    document.documentElement.scrollHeight, document.documentElement.scrollWidth]";

/// Asked for by the page, but neither saved nor left out when it was saved.
pub type Unknown = Rc<RefCell<Vec<String>>>;

/// A folder for WebView2's own files. `slot` tells processes that run at once apart.
pub fn profile(slot: &str) -> PathBuf {
    std::env::temp_dir()
        .join("rust-browser-saved-pages")
        .join(slot)
}

/// Has the browser get every file from the folder, all of them read beforehand.
pub fn answer_from(browser: &Browser, folder: &Folder) -> Result<Unknown> {
    let left_out: Vec<String> = folder
        .page()?
        .left_out
        .into_iter()
        .map(|left| left.address)
        .collect();
    let mut files = HashMap::new();
    for mut got in folder.files()? {
        // Now, and not while someone measures how long a page takes.
        got.bytes = got.unpacked()?;
        got.headers.retain(|(name, _)| name != "content-encoding");
        files.insert(got.address.clone(), got);
    }
    let unknown = Unknown::default();
    let missing = unknown.clone();
    browser.answer_with(Box::new(move |address: &str, _: Kind| {
        let got = files.get(address).cloned();
        if got.is_none() && !left_out.iter().any(|left| left == address) {
            missing.borrow_mut().push(address.to_owned());
        }
        got
    }));
    Ok(unknown)
}

/// Waits until nothing on the page moves any more.
pub fn settle(browser: &mut Browser, address: &str) -> Result<()> {
    let mut last = String::new();
    let start = Instant::now();
    while start.elapsed() < LOADING {
        browser.wait(Duration::from_millis(100));
        let now = browser.ask(READY)?;
        if now.starts_with("[true") && now == last {
            return Ok(());
        }
        last = now;
    }
    Err(format!("{address} did not come to rest: {last}"))
}

/// What the system engine shows for the page in each of these views. The live site is out
/// of reach: a file that was not saved is an error.
pub fn record(folder: &Folder, views: &[View], slot: &str) -> Result<Vec<Recording>> {
    record_in(&mut open(&profile(slot))?, folder, views)
}

/// A window for saving or recording several pages.
pub fn open(profile: &Path) -> Result<Browser> {
    let mut browser = Browser::open(profile, Use::Program)?;
    // Another page may have had another file at the same address.
    browser.call("Network.enable", &json!({}))?;
    browser.call("Network.setCacheDisabled", &json!({"cacheDisabled": true}))?;
    Ok(browser)
}

pub fn record_in(browser: &mut Browser, folder: &Folder, views: &[View]) -> Result<Vec<Recording>> {
    let unknown = answer_from(browser, folder)?;
    let address = folder.page()?.address;
    let engine = engine_version()?;
    let mut recordings = Vec::new();
    for &view in views {
        browser.set_view(view)?;
        browser.load(&address, LOADING)?;
        settle(browser, &address)?;
        let found = browser.ask(include_str!("../layout.js"))?;
        let layout: Option<Layout> = serde_json::from_str(&found).map_err(|e| e.to_string())?;
        recordings.push(Recording {
            engine: engine.clone(),
            view,
            layout: layout.ok_or_else(|| format!("{address}: layout.js failed"))?,
        });
    }
    let unknown = unknown.take();
    if !unknown.is_empty() {
        return Err(format!(
            "{address} asks for files that were not saved: {unknown:?}"
        ));
    }
    Ok(recordings)
}

/// Records these pages, several at once.
pub fn record_each(pages: &[(Folder, Vec<View>)]) -> Result<Vec<Vec<Recording>>> {
    parts::each(pages, 4, |(folder, views), slot| {
        let views: serde_json::Result<Vec<String>> =
            views.iter().map(serde_json::to_string).collect();
        parts::start(
            "record-run",
            folder,
            slot,
            &views.map_err(|e| e.to_string())?,
        )
    })
}

/// The version of the system engine, by which recordings and measures are known.
pub fn engine_version() -> Result<String> {
    wry::webview_version().map_err(text)
}
