//! Finishes the paragraphs that the walk through the page has read: shapes them and finds
//! where their lines may end, which is most of the work of the flow tree. The second core
//! does it while the walk goes on, if it is free, and this thread helps once there is nothing
//! else to do. Each paragraph is the same whichever of the two finishes it, and all are there
//! before anything looks at them.

use super::{Breaks, Builder, Content, FlowTree, Lists, Paragraph, Sources};
use crate::font::Fonts;
use crate::second_core::Job;
use crate::style::Styles;
use crate::text::{Learned, Shaper};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The walk does not go on while more than this waits, in bytes of text, as each paragraph
/// takes more memory until it is finished.
const MOST_WAITING: usize = 256 * 1024;
/// Less than this is not worth a second thread.
const LEAST_SHARED: usize = 16 * 1024;
/// How much a thread takes at a time.
const TAKEN_AT_ONCE: usize = 4 * 1024;
/// What a paragraph counts for besides its text.
const PARAGRAPH_WORK: usize = 64;

/// Where a paragraph goes.
#[derive(Clone, Copy)]
pub struct Place {
    pub flow: usize,
    /// In the contents of that box, or `None` for its marker.
    pub at: Option<usize>,
}

/// What the two threads share.
#[derive(Default)]
struct Shared {
    waiting: Mutex<Waiting>,
    /// What the second core has finished.
    done: Mutex<Vec<(Place, Paragraph)>>,
}

#[derive(Default)]
struct Waiting {
    paragraphs: VecDeque<(Place, Builder)>,
    /// How much there is to do for them.
    work: usize,
}

/// Paragraphs that are read but not finished. An empty one is in the place of each.
pub struct Finishing {
    shared: Arc<Shared>,
    /// The second core may help.
    on_two: bool,
    second: Option<Job<()>>,
}

/// A thread that panicked leaves nothing that is looked at: the panic goes on in the other.
fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work(builder: &Builder) -> usize {
    builder.paragraph.text.len() + PARAGRAPH_WORK
}

impl Shared {
    fn take_some(&self) -> Vec<(Place, Builder)> {
        let mut waiting = lock(&self.waiting);
        let mut taken = Vec::new();
        let mut much = 0;
        while much < TAKEN_AT_ONCE
            && let Some((place, builder)) = waiting.paragraphs.pop_front()
        {
            much += work(&builder);
            taken.push((place, builder));
        }
        waiting.work -= much;
        taken
    }

    /// What the second core does: all there is, until nothing waits.
    fn finish_all(&self, styles: &Styles, fonts: &Fonts, breaks: Breaks) {
        let mut shaper = Shaper::new(fonts, Learned::default());
        let mut lists = Lists::default();
        loop {
            let taken = self.take_some();
            if taken.is_empty() {
                return;
            }
            let finish = |(place, builder): (Place, Builder)| {
                (
                    place,
                    builder.finish(styles, &mut shaper, breaks, &mut lists),
                )
            };
            let mut finished: Vec<_> = taken.into_iter().map(finish).collect();
            lock(&self.done).append(&mut finished);
        }
    }
}

impl Finishing {
    pub fn new(on_two: bool) -> Finishing {
        Finishing {
            shared: Arc::default(),
            on_two,
            second: None,
        }
    }

    /// Leaves a paragraph to be finished.
    pub fn add(&mut self, place: Place, builder: Builder) {
        let mut waiting = lock(&self.shared.waiting);
        waiting.work += work(&builder);
        waiting.paragraphs.push_back((place, builder));
    }

    /// Whether the walk has to wait until some are finished.
    pub fn has_many(&self) -> bool {
        lock(&self.shared.waiting).work >= MOST_WAITING
    }

    /// Gives the second core something to do, if it is worth it and nobody else uses it.
    pub fn start(&mut self, sources: Sources<'_>, breaks: Breaks) {
        let is_at_work = self.second.as_ref().is_some_and(|job| !job.is_done());
        if !self.on_two || is_at_work || lock(&self.shared.waiting).work < LEAST_SHARED {
            return;
        }
        self.wait();
        let shared = Arc::clone(&self.shared);
        let (styles, fonts) = (Arc::clone(sources.styles), sources.fonts.clone());
        self.second = Job::start(move || shared.finish_all(&styles, &fonts, breaks));
    }

    fn wait(&mut self) {
        if let Some(job) = self.second.take() {
            job.wait();
        }
    }

    /// Finishes some on this thread, and puts them in their places. Once none are left, those
    /// of the second core too, and returns false.
    pub fn finish_some(
        &mut self,
        tree: &mut FlowTree,
        mut finish: impl FnMut(Builder) -> Paragraph,
    ) -> bool {
        let taken = self.shared.take_some();
        let is_left = !taken.is_empty();
        for (place, builder) in taken {
            tree.put(place, finish(builder));
        }
        if !is_left {
            self.wait();
            for (place, paragraph) in lock(&self.shared.done).drain(..) {
                tree.put(place, paragraph);
            }
        }
        is_left
    }
}

impl Drop for Finishing {
    /// The page went away: the second core has nothing more to do for it.
    fn drop(&mut self) {
        *lock(&self.shared.waiting) = Waiting::default();
    }
}

impl FlowTree {
    /// Puts a finished paragraph in its place. Only boxes are ever put in another order, in
    /// containers that hold no lines of their own.
    fn put(&mut self, place: Place, paragraph: Paragraph) {
        let Some(holder) = self.boxes.get_mut(place.flow) else {
            return;
        };
        let paragraph = Arc::new(paragraph);
        match place.at {
            None => holder.marker = Some(paragraph),
            Some(at) => {
                if let Some(Content::Lines(lines)) = holder.contents.get_mut(at) {
                    *lines = paragraph;
                }
            }
        }
    }
}
