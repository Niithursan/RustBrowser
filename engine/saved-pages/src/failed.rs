//! Why a saved page has no memory or speed figure from its page process.

/// Why there is no figure for a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// No page process could be started and given its page area.
    NotStarted,
    /// The page process crashed, or was ended for what it sent.
    Ended,
    /// It took more than its hard limit.
    OverLimit,
    /// Windows was running out of memory, which says nothing about the page.
    LowMemory,
    /// Not all of the page was taken in and drawn.
    Incomplete,
    /// It asked for a file that nobody saved, so its figures would be those of less than the page.
    NotSaved,
    /// It did not open, scroll or change its size within a time that is long for any page.
    TooSlow,
    /// The wheel scrolled a box in the page and not the page.
    BoxScrolled,
}

impl Failed {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Failed::NotStarted => "could not be opened in a page process",
            Failed::Ended => "ends its page process",
            Failed::OverLimit => "takes more than the hard limit of a page process",
            Failed::LowMemory => "was ended because this computer ran low on memory",
            Failed::Incomplete => "is not taken in and drawn whole",
            Failed::NotSaved => "asks for a file that was not saved with it",
            Failed::TooSlow => "does not finish in time",
            Failed::BoxScrolled => "has a box under the pointer that scrolls in its place",
        }
    }

    /// It may be this computer's fault and not the page's, so it is worth another try.
    fn may_pass(self) -> bool {
        matches!(
            self,
            Failed::NotStarted | Failed::LowMemory | Failed::TooSlow
        )
    }
}

/// Measures a second time if the first failed for what may be this computer's fault.
pub(crate) fn twice_if_it_may_pass<T>(
    mut measure: impl FnMut() -> Result<T, Failed>,
) -> Result<T, Failed> {
    match measure() {
        Err(why) if why.may_pass() => measure(),
        result => result,
    }
}
