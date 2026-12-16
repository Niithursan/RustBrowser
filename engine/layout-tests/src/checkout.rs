//! The web-platform-tests checkout: fetched at the pinned commit into the build
//! folder, and read without ever leaving it. What is in it is untrusted data:
//! nothing from it is run.

use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

const REPOSITORY: &str = "https://github.com/web-platform-tests/wpt";
/// The folders with the picture and crash tests for CSS and HTML.
pub const FOLDERS: [&str; 5] = ["acid", "compat", "css", "html", "quirks"];
/// The kinds of file the runner reads; the rest, such as scripts, videos and
/// web fonts, is not fetched.
const KINDS: [&str; 9] = [
    "css", "htm", "html", "png", "svg", "txt", "xht", "xhtml", "xml",
];
/// What tests share, and the Ahem font.
const SHARED: [&str; 4] = [
    "/LICENSE.md",
    "/fonts/Ahem.ttf",
    "/fonts/*.css",
    "/images/*.png",
];
/// Says which commit a finished fetch holds, and which files of it.
const MARKER: &str = "fetched.txt";

pub struct Checkout {
    root: PathBuf,
}

impl Checkout {
    /// An existing folder, whatever it holds.
    pub fn at(root: &Path) -> Result<Checkout, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Checkout { root })
    }

    /// The finished fetch of `commit` at `root`.
    pub fn pinned(root: &Path, commit: &str) -> Result<Checkout, String> {
        match std::fs::read_to_string(root.join(MARKER)) {
            Ok(marker) if marker == contents(commit) => Checkout::at(root),
            _ => Err(format!(
                "web-platform-tests at {commit} is not in {}; run with --fetch",
                root.display()
            )),
        }
    }

    /// Fetches `commit` into `root` unless it is there already. The folder takes
    /// its place only when it is complete.
    pub fn fetch(root: &Path, commit: &str) -> Result<Checkout, String> {
        if let Ok(checkout) = Checkout::pinned(root, commit) {
            return Ok(checkout);
        }
        let partial = root.with_extension("partial");
        let problem = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
        for old in [&partial, &root.to_path_buf()] {
            if old.exists() {
                std::fs::remove_dir_all(old).map_err(|e| problem(old, e))?;
            }
        }
        std::fs::create_dir_all(&partial).map_err(|e| problem(&partial, e))?;
        eprintln!(
            "Fetching web-platform-tests at {commit} into {}",
            root.display()
        );
        git(&partial, &["init", "--quiet"], "")?;
        for setting in ["core.autocrlf=false", "core.longpaths=true"] {
            let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
            git(&partial, &["config", name, value], "")?;
        }
        git(&partial, &["remote", "add", "origin", REPOSITORY], "")?;
        git(
            &partial,
            &["sparse-checkout", "set", "--no-cone", "--stdin"],
            &patterns(),
        )?;
        let fetch = ["fetch", "--quiet", "--depth=1", "--filter=blob:none"];
        git(&partial, &[&fetch[..], &["origin", commit]].concat(), "")?;
        git(
            &partial,
            &["checkout", "--quiet", "--detach", "FETCH_HEAD"],
            "",
        )?;
        // Only the files are needed, and a cache of them should be small.
        let history = partial.join(".git");
        std::fs::remove_dir_all(&history).map_err(|e| problem(&history, e))?;
        let marker = partial.join(MARKER);
        std::fs::write(&marker, contents(commit)).map_err(|e| problem(&marker, e))?;
        std::fs::rename(&partial, root).map_err(|e| problem(root, e))?;
        Checkout::at(root)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The path in the checkout that `address` leads to from the page or sheet
    /// at `base`, or `None` for an address that leaves it.
    pub fn local(&self, base: &str, address: &str) -> Option<String> {
        let mut from = url::Url::parse("http://wpt/").ok()?;
        from.set_path(base);
        let to = from.join(address.trim()).ok()?;
        if to.host_str() != Some("wpt") {
            return None;
        }
        Some(decoded(to.path().trim_start_matches('/')))
    }

    /// The bytes of a file, if it is inside the checkout.
    pub fn bytes(&self, path: &str) -> Option<Vec<u8>> {
        let relative = Path::new(path);
        let inside = relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
        if !inside || path.contains([':', '\\']) {
            return None;
        }
        // Follows links, which must not lead out either.
        let file = self.root.join(relative).canonicalize().ok()?;
        file.starts_with(&self.root)
            .then(|| std::fs::read(file).ok())?
    }

    /// A file as text: UTF-16 with a byte order mark, or else UTF-8.
    pub fn text(&self, path: &str) -> Option<String> {
        Some(text_of(&self.bytes(path)?))
    }

    /// Every file in the folders with tests, sorted.
    pub fn files(&self) -> Vec<String> {
        let mut files = Vec::new();
        let mut folders: Vec<String> = FOLDERS.map(str::to_owned).into();
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(self.root.join(&folder)) else {
                continue;
            };
            for entry in entries.flatten() {
                let (Ok(kind), Some(name)) = (
                    entry.file_type(),
                    entry.file_name().to_str().map(str::to_owned),
                ) else {
                    continue;
                };
                let path = format!("{folder}/{name}");
                if kind.is_dir() {
                    folders.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files.sort_unstable();
        files
    }
}

pub fn text_of(bytes: &[u8]) -> String {
    let wide = |from: fn([u8; 2]) -> u16| {
        let units = bytes[2..].as_chunks().0.iter().map(|pair| from(*pair));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            String::from_utf8_lossy(bytes).into_owned()
        }
    }
}

/// `%xx` replaced by what it stands for.
fn decoded(path: &str) -> String {
    let mut out = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| first == b'%');
        let code = code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                rest = &after[2..];
            }
            None => {
                out.push(first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Which files to fetch, as `.gitignore` patterns.
fn patterns() -> String {
    let mut patterns: Vec<String> = SHARED.map(str::to_owned).into();
    for folder in FOLDERS {
        patterns.extend(KINDS.map(|kind| format!("/{folder}/**/*.{kind}")));
    }
    patterns.join("\n") + "\n"
}

fn contents(commit: &str) -> String {
    format!("{commit}\n{}", patterns())
}

fn git(folder: &Path, arguments: &[&str], input: &str) -> Result<(), String> {
    let problem = |e: std::io::Error| format!("git {}: {e}", arguments.join(" "));
    let mut child = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(problem)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).map_err(problem)?;
    }
    let status = child.wait().map_err(problem)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("git {}: {status}", arguments.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> Checkout {
        Checkout::at(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn addresses_lead_to_paths_in_the_checkout() {
        let local = |address: &str| here().local("css/a/test.html", address);
        assert_eq!(local("../b%20c.png?x#y").as_deref(), Some("css/b c.png"));
        assert_eq!(
            local(" /fonts/ahem.css ").as_deref(),
            Some("fonts/ahem.css")
        );
        for outside in ["http://example.com/a", "data:,x", "about:blank"] {
            assert_eq!(local(outside), None, "{outside}");
        }
    }

    #[test]
    fn only_files_inside_the_checkout_are_read() {
        assert!(here().bytes("src/main.rs").is_some());
        for outside in ["../src/lib.rs", "/Cargo.toml", "src\\main.rs", "", "C:/x"] {
            assert!(here().bytes(outside).is_none(), "{outside}");
        }
    }

    #[test]
    fn text_is_read_by_its_byte_order_mark() {
        assert_eq!(text_of(b"\xEF\xBB\xBFa\xFF"), "a\u{fffd}");
        assert_eq!(text_of(b"\xFF\xFEa\0"), "a");
        assert_eq!(text_of(b"\xFE\xFF\0a"), "a");
    }
}
