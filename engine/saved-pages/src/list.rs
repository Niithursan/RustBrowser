//! The list of saved pages in this public repository: addresses, days and checksums, and
//! nothing from the pages themselves.

use crate::recording::View;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// `engine/tests/saved-pages/pages.txt` of this repository.
pub fn path() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/saved-pages/pages.txt"
    ))
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its folder's name.
    pub name: String,
    /// The page of its site that is also recorded in a window half as wide.
    pub narrow: bool,
    /// The page of its site that is also recorded at 150% zoom.
    pub zoomed: bool,
    /// The day it was saved and its folder's checksum.
    pub saved: Option<(String, String)>,
    pub address: String,
}

impl Entry {
    /// The views its layout is recorded in.
    pub fn views(&self) -> Vec<View> {
        let more = [(self.narrow, View::NARROW), (self.zoomed, View::ZOOMED)];
        let more = more
            .into_iter()
            .filter_map(|(wanted, view)| wanted.then_some(view));
        std::iter::once(View::WIDE).chain(more).collect()
    }

    /// Whether a person opens it, because its site does not want programs.
    pub fn by_hand(&self) -> bool {
        web_address::WebAddress::parse(&self.address).is_ok_and(|address| people_only(&address))
    }
}

/// Whether the tool may not ask this server for anything by itself: Project Gutenberg's
/// site is for people only (<https://www.gutenberg.org/policy/robot_access.html>), and the
/// `robots.txt` of `lite.cnn.com` allows programs nothing. LWN's closes the site to several
/// AI crawlers, so the owner decided that no agent fetches anything there (issue #365).
pub fn people_only(address: &web_address::WebAddress) -> bool {
    address.host().is_some_and(|host| {
        let host = host.to_string();
        let of = |site: &str| host == site || host.ends_with(&format!(".{site}"));
        host == "lite.cnn.com" || of("gutenberg.org") || of("lwn.net")
    })
}

/// Reads the list. Lines that start with `#` are remarks.
pub fn read(text: &str) -> Result<Vec<Entry>, String> {
    let lines = text.lines().enumerate();
    let mut entries = Vec::<Entry>::new();
    for (number, line) in lines.filter(|(_, line)| !line.is_empty() && !line.starts_with('#')) {
        let entry = entry(line).ok_or_else(|| format!("line {}: {line:?}", number + 1))?;
        if entries.iter().any(|other| other.name == entry.name) {
            return Err(format!("{} is there twice", entry.name));
        }
        entries.push(entry);
    }
    Ok(entries)
}

fn entry(line: &str) -> Option<Entry> {
    let mut parts = line.split_whitespace();
    let (name, views, day, checksum, address) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    let known = views
        .split(',')
        .all(|view| matches!(view, "wide" | "narrow" | "zoomed"));
    if parts.next().is_some() || !name.chars().all(is_name) || !known {
        return None;
    }
    let has = |view: &str| views.split(',').any(|other| other == view);
    let saved = match (day, checksum) {
        ("-", "-") => None,
        ("-", _) | (_, "-") => return None,
        _ => Some((day.to_owned(), checksum.to_owned())),
    };
    Some(Entry {
        name: name.to_owned(),
        narrow: has("narrow"),
        zoomed: has("zoomed"),
        saved,
        address: address.to_owned(),
    })
}

/// The list's text with the days and checksums of these entries, and every remark kept.
pub fn write(text: &str, entries: &[Entry]) -> String {
    let mut new = String::new();
    for line in text.lines() {
        let name = line.split_whitespace().next();
        match entries
            .iter()
            .find(|entry| Some(entry.name.as_str()) == name)
        {
            Some(entry) if !line.starts_with('#') => new += &written(entry),
            _ => new += line,
        }
        new.push('\n');
    }
    new
}

fn written(entry: &Entry) -> String {
    let mut views = "wide".to_owned();
    for (wanted, name) in [(entry.narrow, ",narrow"), (entry.zoomed, ",zoomed")] {
        views += if wanted { name } else { "" };
    }
    let (day, checksum) = match &entry.saved {
        Some((day, checksum)) => (day.as_str(), checksum.as_str()),
        None => ("-", "-"),
    };
    format!("{} {views} {day} {checksum} {}", entry.name, entry.address)
}

/// Today in UTC, as `2026-12-26`.
pub fn today() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    day(now.as_secs() / 86_400)
}

/// The date so many days after 1970 began (Howard Hinnant's `civil_from_days`, which
/// starts its years in March).
fn day(since_1970: u64) -> String {
    let days = since_1970 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, year) = if month < 10 {
        (month + 3, year)
    } else {
        (month - 9, year + 1)
    };
    format!("{}-{month:02}-{day:02}", year + era * 400)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "# Remarks stay.\n\
        lwn-front wide,narrow,zoomed - - https://lwn.net/\n\
        \n\
        book wide 2026-12-26 abc https://www.gutenberg.org/ebooks/84\n";

    #[test]
    fn a_list_is_read_and_written_back_as_it_was() {
        let mut entries = read(LIST).unwrap();
        assert_eq!(write(LIST, &entries), LIST);
        assert_eq!(entries[0].views(), [View::WIDE, View::NARROW, View::ZOOMED]);
        assert_eq!(entries[1].views(), [View::WIDE]);
        entries[0].saved = Some(("2026-12-27".into(), "def".into()));
        let new = write(LIST, &entries);
        assert_eq!(new, LIST.replace("- -", "2026-12-27 def"));
        assert_eq!(read(&new).unwrap(), entries);
    }

    #[test]
    fn only_a_person_opens_a_site_that_wants_no_programs() {
        let by_hand = |address: &str| {
            let entries = read(&format!("page wide - - {address}\n")).unwrap();
            entries[0].by_hand()
        };
        for address in [
            "https://www.gutenberg.org/ebooks/84",
            "https://lite.cnn.com/",
            "https://lwn.net/Articles/925371/",
            "https://static.lwn.net/",
        ] {
            assert!(by_hand(address), "{address}");
        }
        for address in ["https://danluu.com/", "https://notlwn.net/"] {
            assert!(!by_hand(address), "{address}");
        }
    }

    #[test]
    fn a_line_that_says_something_else_is_refused() {
        for line in [
            "../out wide - - https://lwn.net/",
            "a tall - - https://lwn.net/",
            "a wide - abc https://lwn.net/",
            "a wide - -",
            "a wide - - https://lwn.net/ more",
            "a wide - - https://a.example/\na wide - - https://b.example/",
        ] {
            assert!(read(line).is_err(), "{line}");
        }
    }

    #[test]
    fn the_shipped_list_has_every_site_in_every_view() {
        let entries = read(&std::fs::read_to_string(path()).unwrap()).unwrap();
        let site = |entry: &Entry| {
            let address = web_address::WebAddress::parse(&entry.address).unwrap();
            address.host().unwrap().to_string()
        };
        let mut sites: Vec<String> = entries.iter().map(site).collect();
        sites.sort();
        sites.dedup();
        assert_eq!(sites.len(), 8, "{sites:?}");
        for one in &sites {
            let count = |wanted: fn(&Entry) -> bool| {
                entries
                    .iter()
                    .filter(|e| site(e) == *one && wanted(e))
                    .count()
            };
            assert_eq!((count(|e| e.narrow), count(|e| e.zoomed)), (1, 1), "{one}");
        }
    }

    #[test]
    fn days_are_written_as_dates() {
        for (days, date) in [
            (0, "1970-01-01"),
            (11_016, "2000-02-29"),
            (20_813, "2026-12-26"),
        ] {
            assert_eq!(super::day(days), date);
        }
    }
}
