//! Importing logins from a passwords CSV that another browser exported:
//! Chrome, Edge and Brave (Chromium's `name,url,username,password,note`) and
//! Firefox (`url,username,password,httpRealm,formActionOrigin,guid,...`).
//!
//! The file is hostile text holding passwords in the clear. It is read once
//! into memory and never written anywhere, and no field of it appears in any
//! error, report or `Debug` output: problems name row numbers only. Columns are found by
//! their header names, so column order and the aliases other exporters use do
//! not matter. Every login follows the form helper's rules (`logins`).
use crate::logins;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
};

/// Largest file read (10 MiB). An export of thousands of logins is well
/// below this.
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// Most data rows a file may hold.
pub const MAX_ROWS: usize = 50_000;
/// Most row numbers a report lists for malformed rows.
pub const MAX_LISTED_ROWS: usize = 10;

/// Header names, without regard to case, for each column the importer reads.
/// Chromium's CSV reader accepts these for the address, username and
/// password; Firefox adds `httpRealm`.
const URL_NAMES: [&str; 5] = ["url", "website", "origin", "hostname", "login_uri"];
const USERNAME_NAMES: [&str; 5] = ["username", "user", "login", "account", "login_username"];
const PASSWORD_NAMES: [&str; 2] = ["password", "login_password"];
const REALM_NAMES: [&str; 1] = ["httprealm"];

/// Read a chosen passwords file, refusing a folder, or a file larger than
/// `MAX_FILE_BYTES` before reading it all.
pub fn read_file(path: &Path) -> Result<Vec<u8>, FileError> {
    // Windows cannot open a folder as a file, so its kind is checked first.
    if std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(FileError::NotAFile);
    }
    let file = std::fs::File::open(path).map_err(|_| FileError::Unreadable)?;
    let metadata = file.metadata().map_err(|_| FileError::Unreadable)?;
    if !metadata.is_file() {
        return Err(FileError::NotAFile);
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(FileError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FileError::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(FileError::TooLarge);
    }
    Ok(bytes)
}

/// A login to save. Its `Debug` output shows only the site.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub origin: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

/// A login the profile already has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved<'a> {
    pub origin: &'a str,
    pub username: &'a str,
}

/// What an import adds and what it skipped, and why. Every data row of the
/// file is counted exactly once, so the counts add up to `rows`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Data rows in the file (after the header; blank lines are not rows).
    pub rows: usize,
    pub added: usize,
    /// The profile already had a login for the site and username; it was kept.
    pub already_saved: usize,
    /// An earlier row of the file had the same site and username.
    pub repeated: usize,
    /// Not an HTTPS site, or HTTP on this computer (app logins, plain HTTP).
    pub not_secure: usize,
    /// HTTP authentication logins (Firefox's `httpRealm`).
    pub http_auth: usize,
    /// Sites on the "Never for this site" list.
    pub never_for_site: usize,
    /// Past the most logins kept for one site.
    pub over_limit: usize,
    /// Missing or invalid address, empty or invalid password, invalid
    /// username, or a broken row.
    pub malformed: usize,
    /// The first `MAX_LISTED_ROWS` malformed rows, by data row number from 1.
    pub malformed_rows: Vec<usize>,
}

impl Report {
    /// Every row counted once.
    pub fn counted(&self) -> usize {
        self.added
            + self.already_saved
            + self.repeated
            + self.not_secure
            + self.http_auth
            + self.never_for_site
            + self.over_limit
            + self.malformed
    }

    /// Why rows were skipped, one line for each reason that applies. The lines
    /// hold counts and row numbers only.
    fn skipped(&self) -> Vec<String> {
        let rows: Vec<String> = self.malformed_rows.iter().map(usize::to_string).collect();
        let more = if self.malformed > self.malformed_rows.len() {
            " and more"
        } else {
            ""
        };
        let malformed = format!("empty or not valid (rows {}{more})", rows.join(", "));
        [
            (
                self.already_saved,
                "already saved (the saved login was kept)",
            ),
            (self.repeated, "repeated in the file"),
            (self.not_secure, "not for an HTTPS site"),
            (self.http_auth, "HTTP authentication logins"),
            (self.never_for_site, "for a site set to never save"),
            (self.over_limit, "past the limit of logins for one site"),
            (self.malformed, malformed.as_str()),
        ]
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, reason)| format!("{count} {reason}"))
        .collect()
    }
}

/// How an import ended, as Settings shows it. Holds counts and row numbers
/// only, never a field of the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// Why the import stopped, if it did.
    pub error: Option<String>,
    /// How many logins were added.
    pub summary: String,
    /// Why rows were skipped, one line for each reason.
    pub skipped: Vec<String>,
    /// The file held passwords, so say to delete it.
    pub remind: bool,
    /// The import turned "Save and fill passwords" on.
    pub turned_on: bool,
}

impl Outcome {
    /// The whole file was read and its logins saved.
    pub fn finished(report: &Report, turned_on: bool) -> Self {
        Self {
            error: None,
            summary: summary(report.added),
            skipped: report.skipped(),
            remind: true,
            turned_on,
        }
    }

    /// Saving stopped because of `error`, after `saved` of the logins `report`
    /// counts as added.
    pub fn stopped(error: String, report: &Report, saved: usize, turned_on: bool) -> Self {
        let mut skipped = report.skipped();
        skipped.push(format!(
            "{} not saved, because the import stopped",
            report.added.saturating_sub(saved)
        ));
        Self {
            error: Some(error),
            summary: summary(saved),
            skipped,
            remind: true,
            turned_on,
        }
    }

    /// Nothing was imported, because of `error`.
    pub fn refused(error: String) -> Self {
        Self {
            error: Some(error),
            summary: summary(0),
            skipped: Vec::new(),
            remind: false,
            turned_on: false,
        }
    }

    /// The outcome as one line, for a window that does not show Settings.
    pub fn notice(&self) -> String {
        let mut parts: Vec<String> = self.error.iter().cloned().collect();
        parts.push(self.summary.clone());
        if !self.skipped.is_empty() {
            parts.push(format!("Skipped: {}.", self.skipped.join("; ")));
        }
        if self.remind {
            parts.push(
                "Delete the exported file: it holds your passwords in plain text.".to_owned(),
            );
        }
        parts.join(" ")
    }
}

fn summary(added: usize) -> String {
    match added {
        0 => "No passwords were added.".into(),
        1 => "1 password added.".into(),
        _ => format!("{added} passwords added."),
    }
}

/// Why a whole file was refused. Nothing is imported from a refused file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileError {
    Unreadable,
    NotAFile,
    TooLarge,
    NotUtf8,
    /// No header naming an address and a password column.
    NotPasswords,
    TooManyRows,
}

impl FileError {
    /// The message for the user.
    pub fn message(self) -> String {
        match self {
            Self::Unreadable => "The file could not be read.".into(),
            Self::NotAFile => "Choose a file, not a folder.".into(),
            Self::TooLarge => format!(
                "The file is larger than {} MiB.",
                MAX_FILE_BYTES / (1024 * 1024)
            ),
            Self::NotUtf8 => "The file is not valid UTF-8 text.".into(),
            Self::NotPasswords => "This is not a passwords file exported from Chrome, Edge, Brave or Firefox (a CSV file with url and password columns).".into(),
            Self::TooManyRows => format!(
                "The file has more than {MAX_ROWS} rows."
            ),
        }
    }
}

/// The logins to save from a passwords CSV, and the report of the import.
///
/// `saved` is the profile's logins, `never` its "Never for this site"
/// origins, and `per_site` the most logins kept for one site (already saved
/// ones count). A login clashing with a saved one (same origin and username)
/// keeps the saved one; rows repeating an earlier row are dropped.
pub fn plan(
    bytes: &[u8],
    saved: &[Saved<'_>],
    never: &[String],
    per_site: usize,
) -> Result<(Vec<Login>, Report), FileError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(FileError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| FileError::NotUtf8)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = Records::new(text);
    let header = loop {
        match records.next() {
            Some((fields, true)) if blank(&fields) => continue,
            Some((fields, _)) => break fields,
            None => return Err(FileError::NotPasswords),
        }
    };
    let columns = Columns::find(&header).ok_or(FileError::NotPasswords)?;

    let saved_keys: HashSet<(&str, &str)> = saved.iter().map(|s| (s.origin, s.username)).collect();
    let mut per_origin: HashMap<String, usize> = HashMap::new();
    for login in saved {
        *per_origin.entry(login.origin.to_owned()).or_default() += 1;
    }
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut added = Vec::new();
    let mut report = Report::default();

    while let Some((fields, complete)) = records.next() {
        if complete && blank(&fields) {
            continue;
        }
        report.rows += 1;
        if report.rows > MAX_ROWS {
            return Err(FileError::TooManyRows);
        }
        let row = report.rows;
        let malformed = |report: &mut Report| {
            report.malformed += 1;
            if report.malformed_rows.len() < MAX_LISTED_ROWS {
                report.malformed_rows.push(row);
            }
        };
        let (Some(url), Some(password)) = (fields.get(columns.url), fields.get(columns.password))
        else {
            malformed(&mut report);
            continue;
        };
        if !complete {
            malformed(&mut report);
            continue;
        }
        let username = columns
            .username
            .and_then(|at| fields.get(at))
            .map_or("", String::as_str);
        if columns
            .realm
            .and_then(|at| fields.get(at))
            .is_some_and(|realm| !realm.is_empty())
        {
            report.http_auth += 1;
            continue;
        }
        let url = url.trim();
        if url.is_empty() || url::Url::parse(url).is_err() {
            malformed(&mut report);
            continue;
        }
        let Some(origin) = logins::origin(url) else {
            report.not_secure += 1;
            continue;
        };
        if !logins::valid_username(username) || !logins::valid_password(password) {
            malformed(&mut report);
            continue;
        }
        if never.contains(&origin) {
            report.never_for_site += 1;
            continue;
        }
        if saved_keys.contains(&(origin.as_str(), username)) {
            report.already_saved += 1;
            continue;
        }
        let key = (origin, username.to_owned());
        // A row repeating an earlier one is a repeat whatever became of
        // the earlier one.
        if !seen.insert(key.clone()) {
            report.repeated += 1;
            continue;
        }
        let count = per_origin.entry(key.0.clone()).or_default();
        if *count >= per_site {
            report.over_limit += 1;
            continue;
        }
        *count += 1;
        added.push(Login {
            origin: key.0.clone(),
            username: key.1.clone(),
            password: password.clone(),
        });
        report.added += 1;
    }
    Ok((added, report))
}

/// Where the columns the importer reads are.
struct Columns {
    url: usize,
    password: usize,
    username: Option<usize>,
    realm: Option<usize>,
}

impl Columns {
    /// The columns a header names, if it names an address and a password
    /// column. When several names of one column appear, the first in its list
    /// is used; a name written twice refuses the header.
    fn find(header: &[String]) -> Option<Self> {
        let find = |names: &[&str]| -> Result<Option<usize>, ()> {
            for name in names {
                let mut found = header
                    .iter()
                    .enumerate()
                    .filter(|(_, written)| written.trim().eq_ignore_ascii_case(name))
                    .map(|(at, _)| at);
                if let Some(at) = found.next() {
                    return match found.next() {
                        Some(_) => Err(()),
                        None => Ok(Some(at)),
                    };
                }
            }
            Ok(None)
        };
        Some(Self {
            url: find(&URL_NAMES).ok()??,
            password: find(&PASSWORD_NAMES).ok()??,
            username: find(&USERNAME_NAMES).ok()?,
            realm: find(&REALM_NAMES).ok()?,
        })
    }
}

/// A line holding nothing but white space.
fn blank(fields: &[String]) -> bool {
    matches!(fields, [only] if only.trim().is_empty())
}

/// The records of RFC 4180 text: fields separated by commas, records by CRLF,
/// LF or CR, fields in double quotes may hold commas, line ends and doubled
/// quotes. A quote inside an unquoted field is kept as text. Each record comes
/// with whether it was complete (false when the text ends inside quotes).
struct Records<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
}

impl<'a> Records<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            rest: text.chars().peekable(),
        }
    }

    fn next(&mut self) -> Option<(Vec<String>, bool)> {
        self.rest.peek()?;
        let mut fields = Vec::new();
        let mut field = String::new();
        let mut quoted = false;
        let mut at_start = true;
        loop {
            let Some(c) = self.rest.next() else {
                fields.push(field);
                return Some((fields, !quoted));
            };
            if quoted {
                if c == '"' {
                    if self.rest.peek() == Some(&'"') {
                        self.rest.next();
                        field.push('"');
                    } else {
                        quoted = false;
                    }
                } else {
                    field.push(c);
                }
                continue;
            }
            match c {
                '"' if at_start => {
                    quoted = true;
                    at_start = false;
                }
                ',' => {
                    fields.push(std::mem::take(&mut field));
                    at_start = true;
                }
                '\r' | '\n' => {
                    if c == '\r' && self.rest.peek() == Some(&'\n') {
                        self.rest.next();
                    }
                    fields.push(field);
                    return Some((fields, true));
                }
                _ => {
                    field.push(c);
                    at_start = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(origin: &str, username: &str, password: &str) -> Login {
        Login {
            origin: origin.into(),
            username: username.into(),
            password: password.into(),
        }
    }

    fn import(csv: &str) -> (Vec<Login>, Report) {
        plan(csv.as_bytes(), &[], &[], logins::MAX_PER_SITE).expect("a passwords file")
    }

    #[test]
    fn a_chrome_export_adds_its_logins_by_origin() {
        let (added, report) = import(
            "name,url,username,password,note\n\
             a.test,https://a.test/login?next=1,me@a.test,secret,\n\
             b.test,https://b.test:8443/,,only-password,a note\n",
        );
        assert_eq!(
            added,
            [
                login("https://a.test", "me@a.test", "secret"),
                login("https://b.test:8443", "", "only-password"),
            ]
        );
        assert_eq!(report.added, 2);
    }
    fn import_into(
        csv: &str,
        saved: &[Saved<'_>],
        never: &[&str],
        per_site: usize,
    ) -> (Vec<Login>, Report) {
        let never: Vec<String> = never.iter().map(|s| s.to_string()).collect();
        let (added, report) =
            plan(csv.as_bytes(), saved, &never, per_site).expect("a passwords file");
        assert_eq!(report.counted(), report.rows, "{report:?}");
        (added, report)
    }

    #[test]
    fn a_firefox_export_adds_its_logins_and_skips_http_authentication() {
        let (added, report) = import(
            "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\
             \"https://a.test\",\"me\",\"pw1\",,\"https://a.test\",\"{1}\",\"1700000000000\",\"1700000000000\",\"1700000000000\"\r\n\
             \"https://intranet.test\",\"me\",\"pw2\",\"Staff only\",,\"{2}\",\"1\",\"1\",\"1\"\r\n\
             \"chrome://FirefoxAccounts\",\"uid\",\"{}\",\"Firefox Accounts credentials\",,\"{3}\",\"1\",\"1\",\"1\"\r\n",
        );
        assert_eq!(added, [login("https://a.test", "me", "pw1")]);
        assert_eq!(
            report,
            Report {
                rows: 3,
                added: 1,
                http_auth: 2,
                ..Report::default()
            }
        );
    }

    #[test]
    fn columns_are_found_by_name_whatever_their_order_and_alias() {
        // Older Edge exports end without `note`; other managers use
        // `login_uri`, `login_username` and `login_password`, and Chromium
        // also reads `website`, `origin`, `hostname`, `user`, `login` and
        // `account`.
        for header in [
            "name,url,username,password",
            "password,username,url,name,note",
            "Name,URL,Username,Password,Note",
            "folder,login_uri,login_username,login_password",
            " website , user , password ",
            "origin,login,password",
            "hostname,account,password",
        ] {
            let mut csv = String::from(header);
            csv.push('\n');
            let names: Vec<String> = header
                .split(',')
                .map(|n| n.trim().to_ascii_lowercase())
                .collect();
            let row: Vec<&str> = names
                .iter()
                .map(|name| {
                    if URL_NAMES.contains(&name.as_str()) {
                        "https://a.test/"
                    } else if USERNAME_NAMES.contains(&name.as_str()) {
                        "me"
                    } else if PASSWORD_NAMES.contains(&name.as_str()) {
                        "pw"
                    } else {
                        "other"
                    }
                })
                .collect();
            csv += &row.join(",");
            let (added, _) = import(&csv);
            assert_eq!(added, [login("https://a.test", "me", "pw")], "{header}");
        }
    }

    #[test]
    fn a_file_without_a_username_column_imports_logins_without_one() {
        let (added, _) = import("url,password\nhttps://a.test,pw\n");
        assert_eq!(added, [login("https://a.test", "", "pw")]);
    }

    #[test]
    fn quoted_fields_keep_commas_quotes_and_line_ends() {
        let (added, report) = import(
            "\u{feff}name,url,username,password,note\r\n\
             \"a, b\",https://a.test,\"say \"\"hi\"\"\",\"p,w\",\"line one\r\nline two\"\r\n\
             b,https://b.test,me,\"pa\"\"ss\",\n\
             c,https://c.test,me,pw\r\n",
        );
        assert_eq!(
            added,
            [
                login("https://a.test", "say \"hi\"", "p,w"),
                login("https://b.test", "me", "pa\"ss"),
                login("https://c.test", "me", "pw"),
            ]
        );
        assert_eq!(report.rows, 3);
    }

    #[test]
    fn a_byte_order_mark_before_the_first_column_is_ignored() {
        let (added, _) = import("\u{feff}url,username,password\r\nhttps://a.test,me,pw\r\n");
        assert_eq!(added, [login("https://a.test", "me", "pw")]);
    }

    #[test]
    fn a_file_without_a_trailing_line_end_or_with_blank_lines_reads_every_row() {
        let (added, report) =
            import("url,username,password\n\nhttps://a.test,me,pw\r\n\r\nhttps://b.test,me,pw");
        assert_eq!(added.len(), 2);
        assert_eq!(report.rows, 2);
    }

    #[test]
    fn a_file_that_is_not_a_passwords_export_is_refused() {
        for csv in [
            "",
            "\u{feff}",
            "\n\n",
            "name,email,phone\nAda,ada@a.test,123\n",
            "url,username,note\nhttps://a.test,me,x\n",
            "username,password\nme,pw\n",
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><DT><A HREF=\"https://a.test\">a</A></DL>",
            "\"url,username,password\"\nhttps://a.test,me,pw\n",
        ] {
            assert_eq!(
                plan(csv.as_bytes(), &[], &[], 20),
                Err(FileError::NotPasswords),
                "{csv:?}"
            );
        }
        assert_eq!(
            plan(b"url,password\nhttps://a.test,\xff\n", &[], &[], 20),
            Err(FileError::NotUtf8)
        );
    }

    #[test]
    fn only_https_and_loopback_sites_are_imported() {
        let (added, report) = import(
            "url,username,password\n\
             http://a.test/,me,pw\n\
             android://hash@com.example.app/,me,pw\n\
             ftp://a.test/,me,pw\n\
             http://localhost:8000/login,me,pw\n\
             http://127.0.0.1/,me,pw\n\
             https://a.test/,me,pw\n",
        );
        assert_eq!(
            added,
            [
                login("http://localhost:8000", "me", "pw"),
                login("http://127.0.0.1", "me", "pw"),
                login("https://a.test", "me", "pw"),
            ]
        );
        assert_eq!(report.not_secure, 3);
    }

    #[test]
    fn malformed_and_empty_rows_are_counted_by_row_number_and_do_not_stop_the_import() {
        let long_password = "p".repeat(logins::MAX_PASSWORD + 1);
        let csv = format!(
            "url,username,password\n\
             ,me,pw\n\
             not a url,me,pw\n\
             https://a.test,me,\n\
             https://a.test,\"a\nb\",pw\n\
             https://a.test,me,{long_password}\n\
             ,,\n\
             https://a.test\n\
             https://ok.test,me,pw\n\
             https://b.test,me,\"unterminated"
        );
        let (added, report) = import_into(&csv, &[], &[], 20);
        assert_eq!(added, [login("https://ok.test", "me", "pw")]);
        assert_eq!(report.malformed, 8);
        assert_eq!(report.malformed_rows, [1, 2, 3, 4, 5, 6, 7, 9]);
    }

    #[test]
    fn never_for_this_site_rows_are_skipped() {
        let (added, report) = import_into(
            "url,username,password\nhttps://a.test/login,me,pw\nhttps://b.test,me,pw\n",
            &[],
            &["https://a.test"],
            20,
        );
        assert_eq!(added, [login("https://b.test", "me", "pw")]);
        assert_eq!(report.never_for_site, 1);
    }

    #[test]
    fn a_clash_with_a_saved_login_keeps_the_saved_one() {
        let saved = [Saved {
            origin: "https://a.test",
            username: "me",
        }];
        let (added, report) = import_into(
            "url,username,password\nhttps://a.test/x,me,new\nhttps://a.test,you,pw\n",
            &saved,
            &[],
            20,
        );
        assert_eq!(added, [login("https://a.test", "you", "pw")]);
        assert_eq!(report.already_saved, 1);
    }

    #[test]
    fn importing_the_same_file_again_adds_nothing() {
        let csv = "url,username,password\nhttps://a.test,me,pw\nhttps://b.test,,pw\n";
        let (first, _) = import(csv);
        let saved: Vec<Saved<'_>> = first
            .iter()
            .map(|l| Saved {
                origin: &l.origin,
                username: &l.username,
            })
            .collect();
        let (again, report) = import_into(csv, &saved, &[], 20);
        assert!(again.is_empty());
        assert_eq!(report.already_saved, 2);
    }

    #[test]
    fn repeated_rows_collapse_to_the_first() {
        let (added, report) = import(
            "url,username,password\nhttps://a.test/one,me,first\nhttps://a.test/two,me,second\nhttps://a.test,Me,third\n",
        );
        assert_eq!(
            added,
            [
                login("https://a.test", "me", "first"),
                login("https://a.test", "Me", "third"),
            ]
        );
        assert_eq!(report.repeated, 1);
    }

    #[test]
    fn the_per_site_limit_counts_saved_logins() {
        let saved = [
            Saved {
                origin: "https://a.test",
                username: "one",
            },
            Saved {
                origin: "https://a.test",
                username: "two",
            },
        ];
        let (added, report) = import_into(
            "url,username,password\n\
             https://a.test,three,pw\n\
             https://a.test,four,pw\n\
             https://a.test,five,pw\n\
             https://b.test,one,pw\n\
             https://b.test,two,pw\n\
             https://b.test,three,pw\n",
            &saved,
            &[],
            3,
        );
        assert_eq!(
            added,
            [
                login("https://a.test", "three", "pw"),
                login("https://b.test", "one", "pw"),
                login("https://b.test", "two", "pw"),
                login("https://b.test", "three", "pw"),
            ]
        );
        assert_eq!(report.over_limit, 2);
    }

    #[test]
    fn a_row_repeating_one_over_the_limit_counts_as_repeated() {
        let (added, report) = import_into(
            "url,username,password\n\
             https://a.test,one,pw\n\
             https://a.test,two,pw\n\
             https://a.test,two,pw\n",
            &[],
            &[],
            1,
        );
        assert_eq!(added, [login("https://a.test", "one", "pw")]);
        assert_eq!((report.over_limit, report.repeated), (1, 1));
    }

    #[test]
    fn a_header_with_several_aliases_uses_the_most_usual_name() {
        let (added, _) = import(
            "origin,url,login,username,password\n\
             https://other.test,https://a.test,other,me,pw\n",
        );
        assert_eq!(added, [login("https://a.test", "me", "pw")]);
        assert_eq!(
            plan(
                b"url,URL,password\nhttps://a.test,https://b.test,pw\n",
                &[],
                &[],
                20
            ),
            Err(FileError::NotPasswords)
        );
    }

    #[test]
    fn blank_lines_before_the_header_are_skipped_and_blank_rows_are_not_rows() {
        let (added, report) =
            import("\r\n  \nurl,username,password\n   \nhttps://a.test,me,pw\n\t\n");
        assert_eq!(added, [login("https://a.test", "me", "pw")]);
        assert_eq!(report.rows, 1);
    }

    #[test]
    fn every_row_is_counted_once() {
        let saved = [Saved {
            origin: "https://saved.test",
            username: "me",
        }];
        let (added, report) = import_into(
            "url,username,password,httpRealm\n\
             https://a.test,me,pw,\n\
             https://a.test,me,pw,\n\
             https://saved.test,me,pw,\n\
             http://plain.test,me,pw,\n\
             https://realm.test,me,pw,Realm\n\
             https://never.test,me,pw,\n\
             https://full.test,one,pw,\n\
             https://full.test,two,pw,\n\
             ,,,\n",
            &saved,
            &["https://never.test"],
            1,
        );
        assert_eq!(added.len(), 2);
        assert_eq!(
            report,
            Report {
                rows: 9,
                added: 2,
                already_saved: 1,
                repeated: 1,
                not_secure: 1,
                http_auth: 1,
                never_for_site: 1,
                over_limit: 1,
                malformed: 1,
                malformed_rows: vec![9],
            }
        );
    }

    #[test]
    fn no_report_error_or_debug_text_holds_a_field_from_the_file() {
        let secrets = ["SECRETUSER", "SECRETPASS", "secret-site.test", "SECRETNOTE"];
        let mut csv = String::from("name,url,username,password,note\n");
        csv += "n,https://secret-site.test,SECRETUSER,SECRETPASS,SECRETNOTE\n";
        csv += "n,https://secret-site.test,SECRETUSER,SECRETPASS,SECRETNOTE\n";
        csv += "n,http://secret-site.test,SECRETUSER,SECRETPASS,SECRETNOTE\n";
        csv += "n,secret-site.test,SECRETUSER,SECRETPASS,SECRETNOTE\n";
        csv += "n,https://secret-site.test,SECRETUSER,\n";
        let (added, report) = import(&csv);
        let mut texts = vec![
            Outcome::finished(&report, true).notice(),
            format!("{report:?}"),
        ];
        for error in [
            FileError::Unreadable,
            FileError::NotAFile,
            FileError::TooLarge,
            FileError::NotUtf8,
            FileError::NotPasswords,
            FileError::TooManyRows,
        ] {
            texts.push(error.message());
        }
        let refused = plan(b"SECRETUSER,SECRETPASS\n", &[], &[], 20).unwrap_err();
        texts.push(refused.message());
        texts.push(format!("{refused:?}"));
        for text in &texts {
            for secret in secrets {
                assert!(!text.contains(secret), "{text}");
            }
        }
        // Debug of a login shows its site, never its username or password.
        let shown = format!("{added:?}");
        assert!(shown.contains("https://secret-site.test"), "{shown}");
        for secret in ["SECRETUSER", "SECRETPASS"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert_eq!(
            Outcome::finished(&report, true).skipped,
            [
                "1 repeated in the file",
                "1 not for an HTTPS site",
                "2 empty or not valid (rows 4, 5)",
            ]
        );
    }

    #[test]
    fn too_many_rows_refuse_the_file() {
        let mut csv = String::from("url,username,password\n");
        for i in 0..=MAX_ROWS {
            csv += &format!("https://a{i}.test,me,pw\n");
        }
        assert_eq!(
            plan(csv.as_bytes(), &[], &[], 20),
            Err(FileError::TooManyRows)
        );
    }

    #[test]
    fn reading_refuses_folders_and_files_over_the_limit_before_reading_them() {
        let dir = std::env::temp_dir().join(format!(
            "rust-browser-password-import-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_file(&dir), Err(FileError::NotAFile));
        assert_eq!(
            read_file(&dir.join("missing.csv")),
            Err(FileError::Unreadable)
        );
        let large = dir.join("large.csv");
        let file = std::fs::File::create(&large).unwrap();
        // A sparse length: the check must refuse it from its size alone.
        file.set_len(MAX_FILE_BYTES + 1).unwrap();
        drop(file);
        assert_eq!(read_file(&large), Err(FileError::TooLarge));
        let small = dir.join("small.csv");
        std::fs::write(&small, "url,password\nhttps://a.test,pw\n").unwrap();
        assert_eq!(
            read_file(&small).unwrap(),
            b"url,password\nhttps://a.test,pw\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_outcome_says_what_was_added_and_why_the_rest_was_not() {
        let report = Report {
            rows: 9,
            added: 2,
            already_saved: 1,
            not_secure: 2,
            never_for_site: 1,
            over_limit: 1,
            malformed: 2,
            malformed_rows: vec![3, 7],
            ..Default::default()
        };
        let outcome = Outcome::finished(&report, true);
        assert_eq!(outcome.summary, "2 passwords added.");
        assert_eq!(outcome.error, None);
        assert!(outcome.turned_on);
        assert_eq!(
            outcome.skipped,
            [
                "1 already saved (the saved login was kept)",
                "2 not for an HTTPS site",
                "1 for a site set to never save",
                "1 past the limit of logins for one site",
                "2 empty or not valid (rows 3, 7)",
            ]
        );
        assert_eq!(
            outcome.notice(),
            "2 passwords added. Skipped: 1 already saved (the saved login was kept); 2 not for an HTTPS site; 1 for a site set to never save; 1 past the limit of logins for one site; 2 empty or not valid (rows 3, 7). Delete the exported file: it holds your passwords in plain text."
        );
    }

    #[test]
    fn an_import_that_stops_part_way_says_why_and_what_it_had_added() {
        let refused = Outcome::refused("The keyring is locked.".into());
        assert_eq!(
            refused.notice(),
            "The keyring is locked. No passwords were added."
        );
        let report = Report {
            rows: 6,
            added: 5,
            already_saved: 1,
            ..Default::default()
        };
        let partly = Outcome::stopped("The keyring is locked.".into(), &report, 1, true);
        assert_eq!(partly.summary, "1 password added.");
        assert_eq!(
            partly.skipped,
            [
                "1 already saved (the saved login was kept)",
                "4 not saved, because the import stopped",
            ]
        );
        assert!(partly.remind && !refused.remind);
        assert!(partly.turned_on);
    }
}
