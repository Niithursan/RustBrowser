//! How one saved page lies in its folder:
//!
//! - `page.json`: its address, the day, and every file with its address and headers
//! - `files/`: the files, byte for byte as they came
//! - `system-engine/`: what the system engine showed ([`crate::recording`])

use crate::recording::View;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::fs;
use std::path::{Component, Path, PathBuf};

const PAGE: &str = "page.json";
/// A file of a page unpacked to more than this is refused.
const MOST_UNPACKED: usize = 64 * 1024 * 1024;

/// Only headers that change what a page shows or how long it may be kept. Others can hold
/// what is nobody's business: Wikipedia sends each visitor's own network address back.
const KEPT_HEADERS: [&str; 12] = [
    "access-control-allow-origin",
    "cache-control",
    "content-encoding",
    "content-language",
    "content-security-policy",
    "content-type",
    "cross-origin-resource-policy",
    "etag",
    "last-modified",
    "link",
    "referrer-policy",
    "x-content-type-options",
];

/// What `page.json` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPage {
    pub address: String,
    /// The day, as `2026-12-26`.
    pub saved: String,
    /// Opened by a person in a window, because the site asks for people only. WebView2
    /// then fetched the files and handed them over unpacked.
    pub by_hand: bool,
    /// The page itself comes first.
    pub files: Vec<SavedFile>,
    /// What the page asked for and we did not ask its server for.
    pub left_out: Vec<LeftOut>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFile {
    /// As the page asked for it.
    pub address: String,
    /// Where redirects led, if there were any.
    pub moved_to: Option<String>,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Its name in `files/`.
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub address: String,
    pub reason: String,
}

/// A page to save or record.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub folder: Folder,
    pub address: String,
    /// The views its layout is recorded in.
    pub views: Vec<View>,
}

/// A file as it came, before it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Got {
    pub address: String,
    pub moved_to: Option<String>,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub bytes: Vec<u8>,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// Its contents as a browser reads them.
    pub fn unpacked(&self) -> Result<Vec<u8>, String> {
        match self.header("content-encoding").map(str::trim) {
            None | Some("" | "identity") => Ok(self.bytes.clone()),
            Some("gzip" | "x-gzip") => {
                gunzip(&self.bytes).ok_or_else(|| format!("{}: its gzip is damaged", self.address))
            }
            Some(other) => Err(format!("{}: packed as {other}", self.address)),
        }
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let found = headers.iter().find(|(header, _)| header == name);
    found.map(|(_, value)| value.as_str())
}

/// The headers that are kept, with their names in lower case.
pub fn kept_headers(headers: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    let lower = headers
        .into_iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value));
    lower
        .filter(|(name, _)| KEPT_HEADERS.contains(&name.as_str()))
        .collect()
}

/// The folder of one saved page.
#[derive(Clone, Debug)]
pub struct Folder(PathBuf);

impl Folder {
    /// `name` is from the list, which allows only letters, digits and hyphens.
    pub fn new(pages: &Path, name: &str) -> Folder {
        Folder(pages.join(name))
    }

    pub fn at(path: &Path) -> Folder {
        Folder(path.to_owned())
    }

    /// The name of the page in the list.
    pub fn name(&self) -> String {
        let name = self.0.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn page(&self) -> Result<SavedPage, String> {
        self.read(PAGE)
    }

    /// Writes the page in place of what was there, recordings included: those were of the
    /// old copy.
    pub fn save(&self, mut page: SavedPage, files: &[Got]) -> Result<(), String> {
        let new = self.0.with_extension("new");
        if new.exists() {
            fs::remove_dir_all(&new).map_err(|e| problem(&new, e))?;
        }
        fs::create_dir_all(new.join("files")).map_err(|e| problem(&new, e))?;
        page.files = Vec::new();
        for (number, got) in files.iter().enumerate() {
            let file = format!("{number:03}.{}", ending(got.header("content-type")));
            let path = new.join("files").join(&file);
            fs::write(&path, &got.bytes).map_err(|e| problem(&path, e))?;
            page.files.push(SavedFile {
                address: got.address.clone(),
                moved_to: got.moved_to.clone(),
                status: got.status,
                headers: got.headers.clone(),
                file,
            });
        }
        Folder(new.clone()).write(PAGE, &page)?;
        if self.0.exists() {
            fs::remove_dir_all(&self.0).map_err(|e| problem(&self.0, e))?;
        }
        fs::rename(&new, &self.0).map_err(|e| problem(&self.0, e))
    }

    /// Every file of the page, as it came.
    pub fn files(&self) -> Result<Vec<Got>, String> {
        let files = self.page()?.files.into_iter();
        files
            .map(|saved| {
                Ok(Got {
                    bytes: self.bytes(&format!("files/{}", saved.file))?,
                    address: saved.address,
                    moved_to: saved.moved_to,
                    status: saved.status,
                    headers: saved.headers,
                })
            })
            .collect()
    }

    /// Reads one JSON file of the folder, such as a recording.
    pub fn read<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        let bytes = self.bytes(name)?;
        serde_json::from_slice(&bytes).map_err(|e| problem(&self.0.join(name), e))
    }

    pub fn write<T: Serialize>(&self, name: &str, value: &T) -> Result<(), String> {
        let path = self.0.join(name);
        let folder = path.parent().unwrap_or(&self.0);
        fs::create_dir_all(folder).map_err(|e| problem(folder, e))?;
        let mut json = serde_json::to_string_pretty(value).map_err(|e| problem(&path, e))?;
        json.push('\n');
        fs::write(&path, json).map_err(|e| problem(&path, e))
    }

    fn bytes(&self, name: &str) -> Result<Vec<u8>, String> {
        let relative = Path::new(name);
        let mut parts = relative.components();
        if !parts.all(|part| matches!(part, Component::Normal(_))) {
            return Err(format!("{name:?} leads out of {}", self.0.display()));
        }
        let path = self.0.join(relative);
        fs::read(&path).map_err(|e| problem(&path, e))
    }

    /// One number for everything in the folder: SHA-256 over a line for each file, sorted
    /// by name, with its own SHA-256.
    pub fn checksum(&self) -> Result<String, String> {
        let mut names = Vec::new();
        list(&self.0, "", &mut names)?;
        names.sort_unstable();
        let mut all = Sha256::new();
        for name in names {
            let sum = hex(&Sha256::digest(self.bytes(&name)?));
            all.update(format!("{sum}  {name}\n"));
        }
        Ok(hex(&all.finalize()))
    }
}

/// Every file below `folder`, with `/` between the parts of its name on every system.
fn list(folder: &Path, before: &str, names: &mut Vec<String>) -> Result<(), String> {
    for entry in fs::read_dir(folder).map_err(|e| problem(folder, e))? {
        let entry = entry.map_err(|e| problem(folder, e))?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| problem(folder, "a name that is not text"))?;
        let name = format!("{before}{name}");
        if entry.file_type().map_err(|e| problem(folder, e))?.is_dir() {
            list(&entry.path(), &format!("{name}/"), names)?;
        } else {
            names.push(name);
        }
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut text = String::new();
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(crate) fn problem(path: &Path, what: impl std::fmt::Display) -> String {
    format!("{}: {what}", path.display())
}

/// For people who look into the folder; nothing goes by it.
fn ending(content_type: Option<&str>) -> &'static str {
    let kind = content_type.unwrap_or_default().split(';').next();
    match kind.unwrap_or_default().trim() {
        "text/html" => "html",
        "text/css" => "css",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        "font/woff2" => "woff2",
        _ => "bin",
    }
}

/// Unpacks one gzip member (RFC 1952). It is whole if it has the length that its last four
/// bytes say; its checksum is not looked at.
fn gunzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let &[0x1f, 0x8b, 8, flags, ..] = bytes else {
        return None;
    };
    let mut rest = bytes.get(10..)?;
    if flags & 4 != 0 {
        let length = usize::from(u16::from_le_bytes([*rest.first()?, *rest.get(1)?]));
        rest = rest.get(2 + length..)?;
    }
    // A name and a remark, each ended by a zero.
    for flag in [8, 16] {
        if flags & flag != 0 {
            let end = rest.iter().position(|&byte| byte == 0)?;
            rest = rest.get(end + 1..)?;
        }
    }
    if flags & 2 != 0 {
        rest = rest.get(2..)?;
    }
    let (packed, end) = rest.split_at_checked(rest.len().checked_sub(8)?)?;
    let unpacked =
        miniz_oxide::inflate::decompress_to_vec_with_limit(packed, MOST_UNPACKED).ok()?;
    let length = u32::from_le_bytes(end.get(4..)?.try_into().ok()?);
    (u32::try_from(unpacked.len()) == Ok(length)).then_some(unpacked)
}

#[cfg(test)]
mod tests;
