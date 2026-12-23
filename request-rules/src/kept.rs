//! Style sheets and pictures that a tab uses again without asking for them, in memory
//! only, as long as it stays on one site and their servers allow it.

use crate::question::Question;
use crate::{Answer, FileKind, Text};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use web_address::WebAddress;

/// The most that one tab keeps, and the largest file it does.
const MOST: usize = 8 * 1024 * 1024;
const MOST_OF_ONE: usize = 1024 * 1024;
/// What a file counts beside everything a server or page decides the length of, so that
/// very many small ones have an end too.
const EACH: usize = 1024;
/// Nothing is good for longer.
const LONGEST: Duration = Duration::from_secs(365 * 24 * 60 * 60);

#[derive(Debug, Default)]
pub struct KeptFiles {
    /// The one that was used last is the last.
    files: VecDeque<KeptFile>,
    size: usize,
}

/// A file as it was passed on, or what there is of it so far.
#[derive(Clone, Debug)]
pub struct KeptFile {
    kind: FileKind,
    address: WebAddress,
    /// Of a style sheet.
    pub text: Option<Text>,
    pub contents: Vec<u8>,
    /// From then on it is asked for again.
    until: Instant,
}

impl KeptFile {
    /// The start of a file that may be kept, by this answer to the question for it, which
    /// was asked for a page that was opened at `opened`.
    pub fn begin(
        kind: FileKind,
        question: &Question,
        text: Option<Text>,
        answer: &Answer,
        opened: Instant,
    ) -> Option<KeptFile> {
        // One that has moved may move elsewhere the next time.
        let may_differ = question.has_moved() || words(answer, "vary").any(|word| word == "*");
        if answer.status != 200 || may_differ {
            return None;
        }
        Some(KeptFile {
            kind,
            address: question.address().clone(),
            text,
            contents: Vec::new(),
            until: opened.checked_add(good_for(answer)?)?,
        })
    }

    /// Adds a piece. False once the file is too large to be kept.
    pub fn add(&mut self, piece: &[u8]) -> bool {
        let fits = self.contents.len() + piece.len() <= MOST_OF_ONE;
        if fits {
            self.contents.extend(piece);
        }
        fits
    }

    fn size(&self) -> usize {
        let text = self.text.as_ref().map_or(0, |text| {
            text.address.as_str().len() + text.charset.as_ref().map_or(0, String::len)
        });
        self.contents.len() + self.address.as_str().len() + text + EACH
    }
}

impl KeptFiles {
    /// Keeps a whole file in place of the one before from the same address, and lets go
    /// of those that were not used for the longest time.
    pub fn keep(&mut self, mut file: KeptFile) {
        // It has grown piece by piece, with room for more.
        file.contents.shrink_to_fit();
        self.take(file.kind, &file.address);
        self.size += file.size();
        self.files.push_back(file);
        while self.size > MOST
            && let Some(oldest) = self.files.pop_front()
        {
            self.size -= oldest.size();
        }
    }

    /// The file at this address, if it was still good when the page that wants it was
    /// opened. One moment decides for all files of a page.
    pub fn get(
        &mut self,
        kind: FileKind,
        address: &WebAddress,
        opened: Instant,
    ) -> Option<&KeptFile> {
        let file = self.take(kind, address)?;
        if file.until <= opened {
            return None;
        }
        self.size += file.size();
        self.files.push_back(file);
        self.files.back()
    }

    fn take(&mut self, kind: FileKind, address: &WebAddress) -> Option<KeptFile> {
        let mut files = self.files.iter();
        let at = files.position(|file| file.kind == kind && file.address == *address)?;
        let file = self.files.remove(at)?;
        self.size -= file.size();
        Some(file)
    }
}

/// How long the server says that its answer may be used again. Only a plain number of
/// seconds counts; without one the file is asked for again.
fn good_for(answer: &Answer) -> Option<Duration> {
    let mut seconds = None;
    for word in words(answer, "cache-control") {
        let (name, value) = word.split_once('=').unwrap_or((&word, ""));
        match name {
            "no-store" | "no-cache" => return None,
            "max-age" if seconds.is_none() => seconds = Some(number(value)?),
            "max-age" => return None,
            _ => {}
        }
    }
    let mut age = 0;
    for word in words(answer, "age") {
        age = number(&word)?.max(age);
    }
    let left = Duration::from_secs(seconds?.saturating_sub(age));
    (!left.is_zero()).then_some(left.min(LONGEST))
}

/// The words of this header between commas, in lower case.
fn words<'a>(answer: &'a Answer, name: &'a str) -> impl Iterator<Item = String> + 'a {
    let values = answer.values(name);
    let words = values.flat_map(|value| value.split(|&byte| byte == b','));
    words.map(|word| String::from_utf8_lossy(word.trim_ascii()).to_ascii_lowercase())
}

fn number(text: &str) -> Option<u64> {
    // `parse` would take a sign too.
    let is_plain = text.bytes().all(|byte| byte.is_ascii_digit());
    is_plain.then(|| text.parse().ok()).flatten()
}
