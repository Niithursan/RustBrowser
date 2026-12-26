//! Saves a page: the system engine opens it with scripts off, and whatever it asks for is
//! fetched slowly and kept.

use super::browser::{Browser, Result};
use super::record::{open, profile, settle};
use crate::client::{Client, Kind, Network};
use crate::folder::{Folder, Got, LeftOut, SavedPage};
use crate::recording::View;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// A page of many files on a site that wants long pauses.
const LONGEST: Duration = Duration::from_secs(3600);

#[derive(Default)]
struct Collected {
    files: Vec<Got>,
    left_out: Vec<LeftOut>,
}

/// Saves each page with everything the system engine wants for it in these views. They
/// share one client, so that a file they have in common is asked for once.
pub fn save<N: Network + 'static>(
    client: Client<N>,
    pages: &[(Folder, String, Vec<View>)],
    day: &str,
) -> Result<()> {
    save_in(&mut open(&profile("save"))?, client, pages, day)
}

pub fn save_in<N: Network + 'static>(
    browser: &mut Browser,
    client: Client<N>,
    pages: &[(Folder, String, Vec<View>)],
    day: &str,
) -> Result<()> {
    let client = Rc::new(RefCell::new(client));
    for (folder, address, views) in pages {
        eprintln!("  {address}");
        let collected = Rc::new(RefCell::new(Collected::default()));
        let (asking, kept) = (client.clone(), collected.clone());
        // This holds up the window while a file is on its way. Nobody uses it.
        browser.answer_with(Box::new(move |address: &str, kind: Kind| {
            let mut kept = kept.borrow_mut();
            if let Some(got) = kept.files.iter().find(|got| got.address == address) {
                return Some(got.clone());
            }
            if kept.left_out.iter().any(|left| left.address == address) {
                return None;
            }
            match asking.borrow_mut().get(address, kind) {
                Ok(got) => {
                    kept.files.push(got.clone());
                    Some(got)
                }
                Err(left) => {
                    eprintln!("    left out: {} ({})", left.address, left.reason);
                    kept.left_out.push(left);
                    None
                }
            }
        }));
        for &view in views {
            browser.set_view(view)?;
            browser.load(address, LONGEST)?;
            settle(browser, address)?;
        }
        let Collected { files, left_out } = collected.take();
        match files.first() {
            Some(page) if page.address == *address && page.status == 200 => {}
            _ => {
                return Err(format!(
                    "{address} did not answer with a page: {left_out:?}"
                ));
            }
        }
        let page = SavedPage {
            address: address.clone(),
            saved: day.to_owned(),
            by_hand: false,
            files: Vec::new(),
            left_out,
        };
        folder.save(page, &files)?;
    }
    Ok(())
}
