//! Opens the live pages of the list once, slowly, and compares each with its saved copy.

use super::browser::{Browser, Result, Use};
use super::record::{record_in, record_open};
use super::save::{Collected, LONGEST, collect};
use crate::client::{Client, Network};
use crate::folder::Wanted;
use crate::live::{Found, NotCompared};
use crate::recording::Recording;
use std::cell::RefCell;
use std::rc::Rc;

/// What a visit found, and what the system engine showed for it on the same day. Both are
/// empty if there was no page to compare.
pub struct Visited {
    pub found: Found,
    pub saved: Vec<Recording>,
    pub live: Vec<Recording>,
}

impl From<Found> for Visited {
    fn from(found: Found) -> Visited {
        Visited {
            found,
            saved: Vec::new(),
            live: Vec::new(),
        }
    }
}

/// Opens each of these pages on its site, and tells `visited` about it. `Wanted::folder` is
/// that of the saved copy, which is only read.
pub fn visit<N: Network + 'static>(
    client: Client<N>,
    pages: &[Wanted],
    visited: impl FnMut(usize, Visited),
) -> Result<()> {
    visit_in(&mut Browser::open(Use::Program)?, client, pages, visited)
}

pub fn visit_in<N: Network + 'static>(
    browser: &mut Browser,
    client: Client<N>,
    pages: &[Wanted],
    mut visited: impl FnMut(usize, Visited),
) -> Result<()> {
    let client = Rc::new(RefCell::new(client));
    for (number, page) in pages.iter().enumerate() {
        eprintln!("  {}", page.address);
        let files = match page.folder.files() {
            Ok(files) => files.into_iter(),
            Err(why) => {
                visited(number, not_recorded("its saved copy", &why).into());
                continue;
            }
        };
        // Pictures seldom change without another address. So most of a page's files are not
        // asked for, and its style sheets always are.
        let is_picture = |kind: &str| kind.starts_with("image/");
        client.borrow_mut().know(
            files.filter(|got| {
                got.status == 200 && got.header("content-type").is_some_and(is_picture)
            }),
        );
        visited(number, visit_one(browser, &client, page));
    }
    Ok(())
}

fn visit_one<N: Network + 'static>(
    browser: &mut Browser,
    client: &Rc<RefCell<Client<N>>>,
    page: &Wanted,
) -> Visited {
    if let Err(why) = browser.without_cache() {
        return not_recorded("the live page", &why).into();
    }
    let collected = collect(browser, client);
    // Once to fetch its files, which takes long because of the pauses, and once with all of
    // them at hand, as its saved copy has them: a font that comes late may never be shown.
    let mut open = || record_open(browser, &page.address, &page.views, LONGEST);
    let fetched = open();
    if let Some(why) = trouble(&collected.borrow()) {
        return why.into();
    }
    let live = fetched.and_then(|_| open());
    if let Some(why) = trouble(&collected.take()) {
        return why.into();
    }
    let live = match live {
        Ok(live) => live,
        Err(why) => return not_recorded("the live page", &why).into(),
    };
    // Anew, as WebView2 may have become another since the copy was saved.
    match record_in(browser, &page.folder, &page.views) {
        Err(why) => not_recorded("its saved copy", &why).into(),
        Ok(saved) => Visited {
            found: Found::between(&saved, &live),
            saved,
            live,
        },
    }
}

fn not_recorded(what: &str, why: &str) -> Found {
    eprintln!("    {what} was not recorded: {why}");
    Found::NotCompared(NotCompared::NotRecorded)
}

/// Why what the browser shows is not the page.
fn trouble(collected: &Collected) -> Option<Found> {
    for left in &collected.failed {
        eprintln!("    did not arrive: {} ({})", left.address, left.reason);
    }
    let Some(page) = collected.files.first() else {
        let is_refused = collected.failed.is_empty() && !collected.left_out.is_empty();
        return Some(Found::NotCompared(if is_refused {
            NotCompared::NotAllowed
        } else {
            NotCompared::NotArrived
        }));
    };
    match (page.status, &page.moved_to) {
        (status @ (404 | 410), _) => Some(Found::Gone(status)),
        (200, Some(to)) => Some(Found::MovedTo(to.clone())),
        (200, None) if collected.failed.is_empty() => None,
        (200, None) => Some(Found::NotCompared(NotCompared::NotArrived)),
        (status, _) => Some(Found::NotCompared(NotCompared::Status(status))),
    }
}
