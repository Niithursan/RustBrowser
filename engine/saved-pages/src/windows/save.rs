//! Saves a page: the system engine opens it with scripts off, and whatever it asks for is
//! fetched slowly and kept.

use super::browser::{Browser, Result, Use};
use super::record::{go_through, settle};
use crate::client::{Client, Kind, Missing, Network};
use crate::folder::{Got, LeftOut, SavedPage, Wanted};
use crate::recording::View;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// A page of many files on a site that wants long pauses.
pub const LONGEST: Duration = Duration::from_secs(3600);

/// What a page asked for.
#[derive(Default)]
pub struct Collected {
    /// The page itself comes first.
    pub files: Vec<Got>,
    pub left_out: Vec<LeftOut>,
    pub failed: Vec<LeftOut>,
}

/// Has the client fetch what the browser asks for from now on, each file once.
pub fn collect<N: Network + 'static>(
    browser: &Browser,
    client: &Rc<RefCell<Client<N>>>,
) -> Rc<RefCell<Collected>> {
    let collected = Rc::new(RefCell::new(Collected::default()));
    let (asking, kept) = (client.clone(), collected.clone());
    // This holds up the window while a file is on its way. Nobody uses it.
    browser.answer_with(Box::new(move |address: &str, kind: Kind| {
        let mut kept = kept.borrow_mut();
        if let Some(got) = kept.files.iter().find(|got| got.address == address) {
            return Some(got.clone());
        }
        let mut missing = kept.left_out.iter().chain(&kept.failed);
        if missing.any(|left| left.address == address) {
            return None;
        }
        // Of a page that is gone or has moved nothing more is needed.
        let page = kept.files.first();
        if page.is_some_and(|page| page.status != 200 || page.moved_to.is_some()) {
            return None;
        }
        let left = |reason: &String| LeftOut {
            address: address.to_owned(),
            reason: reason.clone(),
        };
        let got = asking.borrow_mut().get(address, kind);
        match &got {
            Ok(got) => kept.files.push(got.clone()),
            Err(Missing::NotAsked(why)) => {
                eprintln!("    left out: {address} ({why})");
                kept.left_out.push(left(why));
            }
            Err(Missing::Failed(why)) => kept.failed.push(left(why)),
        }
        got.ok()
    }));
    collected
}

/// Saves each page with everything the system engine wants for it, and gives those that are
/// there now. A page that fails does not keep the others from being saved. They share one
/// client, so that a file they have in common is asked for once.
pub fn save<N: Network + 'static>(
    client: Client<N>,
    pages: &[Wanted],
    day: &str,
) -> Result<Vec<usize>> {
    save_in(&mut Browser::open(Use::Program)?, client, pages, day)
}

pub fn save_in<N: Network + 'static>(
    browser: &mut Browser,
    client: Client<N>,
    pages: &[Wanted],
    day: &str,
) -> Result<Vec<usize>> {
    browser.without_cache()?;
    let client = Rc::new(RefCell::new(client));
    let mut saved = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        eprintln!("  {}", page.address);
        match save_one(browser, &client, page, day) {
            Ok(()) => saved.push(number),
            Err(why) => eprintln!("  not saved: {}: {why}", page.address),
        }
    }
    Ok(saved)
}

fn save_one<N: Network + 'static>(
    browser: &mut Browser,
    client: &Rc<RefCell<Client<N>>>,
    page: &Wanted,
    day: &str,
) -> Result<()> {
    let address = &page.address;
    let collected = collect(browser, client);
    // Opened anew at the zoom its memory is read at, as it may then ask for other files
    // than when it is zoomed later.
    let opened = [View::ZOOMED, View::WIDE].iter().try_for_each(|&view| {
        browser.set_view(view)?;
        browser.load(address, LONGEST)?;
        settle(browser, address)
    });
    let shown = opened.and_then(|()| go_through(browser, address));
    let Collected {
        files,
        left_out,
        failed,
    } = collected.take();
    if !failed.is_empty() {
        return Err(format!("these files failed: {failed:?}"));
    }
    let Some(first) = files.first() else {
        return Err(format!("it was left out: {left_out:?}"));
    };
    if first.status != 200 {
        return Err(format!("its server answered {}", first.status));
    }
    if let Some(to) = &first.moved_to {
        // Addresses in it start from there.
        return Err(format!("it has moved to {to}, which belongs in the list"));
    }
    shown?;
    let saved = SavedPage {
        address: address.clone(),
        saved: day.to_owned(),
        by_hand: false,
        files: Vec::new(),
        left_out,
    };
    page.folder.save(saved, &files)
}
