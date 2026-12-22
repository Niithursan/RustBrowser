//! The contents of a page on their way from the library that fetches to a page
//! process.

use crate::Failure;

/// The most contents of one page that are passed on, in bytes as they were sent.
pub const MOST_CONTENTS: usize = 16 * 1024 * 1024;

/// How the contents of a page ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Everything was passed on.
    Whole,
    /// The page is longer than [`MOST_CONTENTS`]. That much of it was passed on, and
    /// the rest is not fetched.
    TooLong,
    /// Something was passed on before this happened.
    Incomplete(Failure),
}

/// Counts what is passed on of one page.
#[derive(Debug, Default)]
pub struct PageContents {
    passed_on: usize,
}

impl PageContents {
    /// Takes what the library has fetched, as it says it: a piece, `None` once that
    /// was all, or a failure. Gives the part to pass on, and how the page ends if it
    /// ends after that. A failure before anything was passed on stays one.
    pub fn pass_on<'a>(
        &mut self,
        fetched: Result<Option<&'a [u8]>, Failure>,
    ) -> Result<(&'a [u8], Option<End>), Failure> {
        let piece = match fetched {
            Ok(Some(piece)) => piece,
            Ok(None) => return Ok((&[], Some(End::Whole))),
            Err(failure) if self.passed_on == 0 => return Err(failure),
            Err(failure) => return Ok((&[], Some(End::Incomplete(failure)))),
        };
        let fitting = piece.len().min(MOST_CONTENTS - self.passed_on);
        self.passed_on += fitting;
        let end = (fitting < piece.len()).then_some(End::TooLong);
        Ok((&piece[..fitting], end))
    }
}
