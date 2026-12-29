//! Records the layout that the system engine gives a saved page.

use super::browser::{Browser, LOADING, Result, Use, text};
use super::parts;
use crate::client::Kind;
use crate::folder::{Folder, Wanted};
use crate::recording::{Layout, Recording, View};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Whether all pictures and fonts are there, and how long the page is.
const READY: &str = "[document.readyState === 'complete' && document.fonts.status === 'loaded' \
    && [...document.images].every(image => image.complete), \
    document.documentElement.scrollHeight, document.documentElement.scrollWidth]";

/// Every zoom that is recorded or measured, in percent.
const ZOOMS: [u32; 10] = [100, 110, 125, 150, 175, 200, 250, 300, 400, 500];

/// Asked for by the page, but neither saved nor left out when it was saved.
pub struct Unknown(Rc<RefCell<Vec<String>>>);

impl Unknown {
    /// An error if there was any: what the page shows, and what it takes, is then not what
    /// the site's page does.
    pub fn none(&self) -> Result<()> {
        let unknown = self.0.borrow();
        if unknown.is_empty() {
            return Ok(());
        }
        Err(format!("files that were not saved: {unknown:?}"))
    }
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
    let unknown = Rc::new(RefCell::new(Vec::new()));
    let missing = unknown.clone();
    browser.answer_with(Box::new(move |address: &str, _: Kind| {
        let got = files.get(address).cloned();
        if got.is_none() && !left_out.iter().any(|left| left == address) {
            missing.borrow_mut().push(address.to_owned());
        }
        got
    }));
    Ok(Unknown(unknown))
}

/// Waits until nothing on the page moves any more.
pub fn settle(browser: &mut Browser, address: &str) -> Result<()> {
    settle_within(browser, address, LOADING)
}

fn settle_within(browser: &mut Browser, address: &str, longest: Duration) -> Result<()> {
    let mut last = String::new();
    let start = Instant::now();
    while start.elapsed() < longest {
        browser.wait(Duration::from_millis(100));
        let now = browser.ask(READY)?;
        if now.starts_with("[true") && now == last {
            return Ok(());
        }
        last = now;
    }
    Err(format!("{address} did not come to rest: {last}"))
}

/// Has the page load each picture in every sharpness that it names. Which one it shows can
/// go by what is there already, and so by which file arrives first.
const ALL_SHARPNESSES: &str = "globalThis.everySharpness = [...document.images] \
    .filter(image => image.srcset) \
    .flatMap(image => [image.src, ...[...image.srcset.matchAll(/(\\S*[^\\s,])(\\s[^,]*)?(,|$)/g)] \
        .map(found => found[1])]) \
    .filter(address => address) \
    .map(address => Object.assign(new Image(), { src: address })); \
    0";
const ARE_THERE: &str = "globalThis.everySharpness.every(image => image.complete)";

/// Shows a page that has loaded in every size and at every zoom that it is recorded or
/// measured in, so that it asks for the files it needs only there, such as sharper pictures.
pub fn go_through(browser: &mut Browser, address: &str) -> Result<()> {
    let widths = (View::NARROW.width..=View::WIDE.width).step_by(80);
    let widths = widths.map(|width| View {
        width,
        ..View::WIDE
    });
    let zooms = ZOOMS.map(|zoom| View { zoom, ..View::WIDE });
    for view in widths.chain(zooms).chain([View::WIDE]) {
        browser.set_view(view)?;
        settle(browser, address)?;
    }
    browser.ask(ALL_SHARPNESSES)?;
    let start = Instant::now();
    while browser.ask(ARE_THERE)? != "true" {
        if start.elapsed() > LOADING {
            return Err(format!("{address}: its pictures did not arrive"));
        }
        browser.wait(Duration::from_millis(100));
    }
    Ok(())
}

/// What the system engine shows for the page in each of these views. The live site is out
/// of reach: a file that was not saved is an error.
pub fn record(folder: &Folder, views: &[View]) -> Result<Vec<Recording>> {
    record_in(&mut Browser::open(Use::Program)?, folder, views)
}

pub fn record_in(browser: &mut Browser, folder: &Folder, views: &[View]) -> Result<Vec<Recording>> {
    // Another page may have had another file at the same address.
    browser.without_cache()?;
    let unknown = answer_from(browser, folder)?;
    let address = folder.page()?.address;
    let recordings = record_open(browser, &address, views, LOADING)?;
    unknown.none().map_err(|e| format!("{address}: {e}"))?;
    Ok(recordings)
}

/// Opens the page anew in each view, wherever its files come from, and records it.
pub fn record_open(
    browser: &mut Browser,
    address: &str,
    views: &[View],
    longest: Duration,
) -> Result<Vec<Recording>> {
    let engine = engine_version()?;
    let mut recordings = Vec::new();
    for &view in views {
        browser.set_view(view)?;
        browser.load(address, longest)?;
        settle_within(browser, address, longest)?;
        let found = browser.ask(include_str!("../layout.js"))?;
        let layout: Option<Layout> = serde_json::from_str(&found).map_err(|e| e.to_string())?;
        recordings.push(Recording {
            engine: engine.clone(),
            view,
            layout: layout.ok_or_else(|| format!("{address}: layout.js failed"))?,
        });
    }
    Ok(recordings)
}

/// Records these pages, several at once.
pub fn record_each(pages: &[Wanted]) -> Vec<Result<Vec<Recording>>> {
    parts::each(pages, 4, |page| {
        let views: serde_json::Result<Vec<String>> =
            page.views.iter().map(serde_json::to_string).collect();
        parts::start(
            "record-run",
            &page.folder,
            &views.map_err(|e| e.to_string())?,
        )
    })
}

/// The version of the system engine, by which recordings and measures are known.
pub fn engine_version() -> Result<String> {
    wry::webview_version().map_err(text)
}
