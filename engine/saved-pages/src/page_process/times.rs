//! How long a saved page takes in a real page process (issue #195): from handing it over, or
//! from the turn of the wheel, new size or zoom, until the browser has its copy of the picture
//! that shows it. The steps are the system engine's (`windows/measure.rs`).

use super::{AFTER_OPENING, PageProcesses, Tab};
use crate::failed::Failed;
use crate::folder::{Got, SavedPage};
use crate::own;
use crate::recording::{self, Steps, View, ZOOMS, middle};
use crate::speed::{Figures, IS_OPTIMISED};
use page_bridge::host::{Change, Status};
use std::time::{Duration, Instant};

/// How often a page is opened and how many steps of each kind are taken, as in the system
/// engine, and how often it is scrolled while it loads. Without optimisation the times say
/// nothing: enough to see that all of it works.
const OPENINGS: usize = if IS_OPTIMISED { recording::OPENINGS } else { 2 };
const STEPS: u32 = if IS_OPTIMISED { recording::STEPS } else { 5 };
const SCROLLED_OPENINGS: usize = if IS_OPTIMISED { 5 } else { 1 };
/// How far one turn of the wheel goes, in CSS pixels.
const TURN: f32 = 100.0;
/// Where the pointer is meanwhile, in CSS pixels: beside the text, so that the wheel scrolls
/// the page and no box in it.
const POINTER: (f32, f32) = (2.0, 540.0);
/// A page process that did nothing for this long, and sent nothing, is done with a step.
const AT_REST: Duration = Duration::from_millis(10);
/// A page that is complete with its first picture says so within this time after it.
const SAID_BY: Duration = Duration::from_millis(2);

/// When a page's first picture was there, and when it was complete, in milliseconds.
struct Opening {
    first_show: f64,
    complete: f64,
}

fn since(start: Instant, end: Instant) -> f64 {
    end.saturating_duration_since(start).as_secs_f64() * 1000.0
}

impl PageProcesses {
    /// Times a saved page with its files, the page itself first. Nothing else should run on
    /// the computer meanwhile.
    pub fn times(&self, page: &SavedPage, files: &[Got]) -> Result<Figures, Failed> {
        let first = files.first().ok_or(Failed::Incomplete)?;
        let mut openings = Vec::new();
        for _ in 1..OPENINGS {
            openings.push(self.waiting_tab(page, files)?.timed_opening(first)?);
        }
        // The steps are taken in the tab that was opened last.
        let mut tab = self.waiting_tab(page, files)?;
        openings.push(tab.timed_opening(first)?);
        let of = |time: fn(&Opening) -> f64| middle(openings.iter().skip(1).map(time));
        let (first_show, complete) = (of(|o| o.first_show), of(|o| o.complete));

        tab.rest(AFTER_OPENING)?;
        let scroll = tab.scroll_steps()?;
        // From where a person has read some of the page.
        let wide = View::WIDE;
        let down = Some([0.0, 3.0 * wide.height as f32]);
        tab.process.go_to(own::address(first).to_owned(), down);
        tab.rest(AFTER_OPENING)?;
        let resize = tab.steps(|step| View {
            width: wide.width - 8 * step,
            ..wide
        })?;
        tab.size(wide)?;
        tab.rest(AFTER_OPENING)?;
        let zoom = tab.steps(|step| View {
            zoom: (ZOOMS[step as usize % ZOOMS.len()] * 100.0).round() as u32,
            ..wide
        })?;
        if tab
            .process
            .picture()
            .is_none_or(|picture| !picture.complete)
        {
            return Err(Failed::Incomplete);
        }

        let mut longest_wait: Option<f64> = None;
        for _ in 0..SCROLLED_OPENINGS {
            let wait = self.waiting_tab(page, files)?.longest_wait(first)?;
            longest_wait = longest_wait.into_iter().chain(wait).reduce(f64::max);
        }
        Ok(Figures {
            first_show,
            complete,
            scroll: scroll.map(|steps| steps.most),
            resize: resize.most,
            zoom: zoom.most,
            longest_wait,
        })
    }

    /// A page process that is locked down, knows its page area and waits for its page.
    fn waiting_tab<'a>(&self, page: &'a SavedPage, files: &'a [Got]) -> Result<Tab<'a>, Failed> {
        let mut tab = self.tab(page, files, View::WIDE)?;
        let end = Instant::now() + super::LIMIT;
        while *tab.process.status() != Status::Running {
            if Instant::now() >= end {
                return Err(Failed::NotStarted);
            }
            tab.serve(end, &mut |_| false)?;
        }
        Ok(tab)
    }
}

impl Tab<'_> {
    /// Opens the page and leaves it alone until it is complete.
    fn timed_opening(&mut self, page: &Got) -> Result<Opening, Failed> {
        let start = Instant::now();
        self.open(page);
        let mut first_show = None;
        self.until(|change| {
            if *change == Change::Picture {
                first_show.get_or_insert_with(Instant::now);
            }
            *change == Change::Complete
        })?;
        Ok(Opening {
            complete: since(start, Instant::now()),
            first_show: since(start, first_show.ok_or(Failed::Incomplete)?),
        })
    }

    /// Opens the page and turns the wheel, again as soon as the last turn is answered, until
    /// it is complete. Gives the longest that one waited: for its picture, or for the answer
    /// that there was nothing to scroll, which is what a click waits for too.
    fn longest_wait(&mut self, page: &Got) -> Result<Option<f64>, Failed> {
        self.open(page);
        self.until(|change| *change == Change::Picture)?;
        self.rest(SAID_BY)?;
        let mut longest = None;
        let mut by = TURN;
        while !self.is_complete {
            let start = Instant::now();
            let scrolled = self.turn(by)?;
            let wait = since(start, scrolled.unwrap_or_else(Instant::now));
            longest = Some(longest.map_or(wait, |longest: f64| longest.max(wait)));
            if scrolled.is_none() {
                by = -by;
            }
        }
        Ok(longest)
    }

    /// Turns the wheel where the pointer is, as the browser hands it on.
    fn turn(&mut self, by: f32) -> Result<Option<Instant>, Failed> {
        self.process.pointer_moved(POINTER.0, POINTER.1, false);
        self.scroll(by)
    }

    /// Scrolls down from the top, and back up and down again from each end. Nothing if the
    /// page fits into its window.
    fn scroll_steps(&mut self) -> Result<Option<Steps>, Failed> {
        let mut times = Vec::new();
        let (mut by, mut is_at_end) = (TURN, false);
        while times.len() < STEPS as usize {
            let pictures = self.pictures;
            let start = Instant::now();
            match self.turn(by)? {
                Some(shown) => {
                    is_at_end = false;
                    let last = self.settle()?.unwrap_or(shown);
                    times.push(since(start, last));
                }
                // Something moved, but not the page: its steps would go untimed.
                None if self.pictures > pictures => return Err(Failed::BoxScrolled),
                None if is_at_end => return Ok(None),
                None => {
                    is_at_end = true;
                    by = -by;
                }
            }
        }
        Ok(Some(Steps::of(times)))
    }

    /// Gives the page area another size or zoom at each step.
    fn steps(&mut self, view: impl Fn(u32) -> View) -> Result<Steps, Failed> {
        let mut times = Vec::new();
        for step in 1..=STEPS {
            let start = Instant::now();
            self.size(view(step))?;
            self.until(|change| *change == Change::Picture)?;
            let shown = Instant::now();
            times.push(since(start, self.settle()?.unwrap_or(shown)));
        }
        Ok(Steps::of(times))
    }

    /// Waits until the page process has nothing left to do, and says when the last picture came
    /// meanwhile. A step ends with its last picture, as the system engine's do: a page that is
    /// slow to make its styles for a new size shows with the old ones first, and pictures can
    /// follow once they are decoded.
    fn settle(&mut self) -> Result<Option<Instant>, Failed> {
        let limit = Instant::now() + super::LIMIT;
        let mut last = None;
        while Instant::now() < limit {
            let before = self.process.cycles().ok_or(Failed::Ended)?;
            let end = Instant::now() + AT_REST;
            let mut is_silent = true;
            while Instant::now() < end {
                self.serve(end, &mut |change| {
                    is_silent = false;
                    if *change == Change::Picture {
                        last = Some(Instant::now());
                    }
                    false
                })?;
            }
            if is_silent && self.process.cycles() == Some(before) {
                return Ok(last);
            }
        }
        Err(Failed::TooSlow)
    }
}
