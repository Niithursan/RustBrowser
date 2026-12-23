//! What waits in the browser until a locked-down process reads it.
//!
//! The browser never waits for a process, so everything it has to say goes into a queue.
//! How much of that a process reads is up to the process, and one that was taken over may
//! read nothing and still answer. So the queue has a limit of its own, which counts what
//! the messages take in memory and not only what they say: a server decides into how many
//! pieces it cuts a page, and one of a single byte takes a hundred.

use std::{
    collections::VecDeque,
    mem,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

/// About the most memory that messages to one process may take while they wait. The rules pass
/// on at most 64 MiB for one page with its files (`request_rules::Loader`), and what is
/// left of the page before is dropped, so only a process that does not read gets here.
pub(crate) const MOST_UNREAD: usize = 96 << 20;

/// What one more allocation costs beside its bytes, about.
const PIECE: usize = 32;

/// For how many messages an empty queue keeps room.
const FEW: usize = 64;

/// A message that can be sent to a process, and waits until it reads it.
pub(crate) trait Message: Sized + Send + 'static {
    /// The memory it holds beside itself, in bytes.
    fn holds(&self) -> usize;

    /// Takes `next`, which comes right after it, into itself, or gives it back. Then
    /// nothing more joins this one, so it keeps no memory for that.
    fn join(&mut self, next: Self) -> Option<Self>;

    /// The size whose picture memory it gives back, if it does.
    fn gives_back(&self) -> Option<u32> {
        None
    }
}

/// Messages in the order in which they were added, up to [`MOST_UNREAD`].
pub(crate) struct Waiting<M> {
    messages: VecDeque<M>,
    memory: usize,
    /// More came than may wait. Nothing is kept any more.
    too_much: bool,
}

impl<M: Message> Waiting<M> {
    pub(crate) fn new() -> Waiting<M> {
        Waiting {
            messages: VecDeque::new(),
            memory: 0,
            too_much: false,
        }
    }

    fn cost(message: &M) -> usize {
        // Twice, as the queue grows by doubling.
        2 * size_of::<M>() + PIECE + message.holds()
    }

    pub(crate) fn add(&mut self, message: M) {
        if self.too_much {
            return;
        }
        let rest = match self.messages.back_mut() {
            Some(last) => {
                let before = Waiting::cost(last);
                let rest = last.join(message);
                self.memory = self.memory - before + Waiting::cost(last);
                rest
            }
            None => Some(message),
        };
        if let Some(message) = rest {
            self.memory += Waiting::cost(&message);
            self.messages.push_back(message);
        }
        if self.memory > MOST_UNREAD {
            *self = Waiting {
                too_much: true,
                ..Waiting::new()
            };
        }
    }

    pub(crate) fn next(&mut self) -> Option<M> {
        let message = self.messages.pop_front()?;
        self.memory -= Waiting::cost(&message);
        if self.messages.is_empty() {
            // Not what a long queue took.
            self.messages.shrink_to(FEW);
        }
        Some(message)
    }

    /// Drops every message that is of no use any more.
    pub(crate) fn keep_only(&mut self, of_use: impl Fn(&M) -> bool) {
        self.messages.retain(of_use);
        self.memory = self.messages.iter().map(Waiting::cost).sum();
    }

    pub(crate) fn is_too_much(&self) -> bool {
        self.too_much
    }

    /// All of them, leaving none.
    pub(crate) fn take(&mut self) -> VecDeque<M> {
        self.memory = 0;
        mem::take(&mut self.messages)
    }
}

/// [`Waiting`] between the thread that runs the browser and the one that writes to the
/// process.
pub(crate) struct Outgoing<M> {
    queue: Mutex<Queue<M>>,
    /// Something was added, or nothing more will be.
    added: Condvar,
}

struct Queue<M> {
    waiting: Waiting<M>,
    /// The size whose picture memory a message that waits gives back, or 0.
    giving_back: u32,
    closed: bool,
}

impl<M: Message> Outgoing<M> {
    pub(crate) fn new() -> Outgoing<M> {
        Outgoing {
            queue: Mutex::new(Queue {
                waiting: Waiting::new(),
                giving_back: 0,
                closed: false,
            }),
            added: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Queue<M>> {
        // Nothing below can panic halfway through a change.
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a message, unless it was closed. False if by now too much waits.
    pub(crate) fn add(&self, message: M) -> bool {
        let mut queue = self.lock();
        if !queue.closed {
            queue.waiting.add(message);
            self.added.notify_one();
        }
        !queue.waiting.is_too_much()
    }

    /// Adds `message`, which gives a size's picture memory back, unless one that does so
    /// for the same size still waits. The process cannot have read that, so it may not have sent another
    /// picture, and answers to one that does so all the same would add up.
    pub(crate) fn give_back(&self, message: M) {
        let size = message.gives_back().unwrap_or(0);
        let mut queue = self.lock();
        if !queue.closed && mem::replace(&mut queue.giving_back, size) != size {
            queue.waiting.add(message);
            self.added.notify_one();
        }
    }

    pub(crate) fn keep_only(&self, of_use: impl Fn(&M) -> bool) {
        self.lock().waiting.keep_only(of_use);
    }

    pub(crate) fn is_too_much(&self) -> bool {
        self.lock().waiting.is_too_much()
    }

    /// Waits for the next message. `None` once it was closed and nothing waits.
    pub(crate) fn next(&self) -> Option<M> {
        let mut queue = self.lock();
        loop {
            if let Some(message) = queue.waiting.next() {
                // Before it is written, so before the process can answer it. Another
                // size's may wait by now.
                if message.gives_back() == Some(queue.giving_back) {
                    queue.giving_back = 0;
                }
                return Some(message);
            }
            if queue.closed {
                return None;
            }
            let waited = self.added.wait(queue);
            queue = waited.unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Nothing is added any more; what waits still comes.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.added.notify_one();
    }

    /// The process can be told nothing more, so nothing waits for it.
    pub(crate) fn drop_all(&self) {
        let mut queue = self.lock();
        queue.closed = true;
        queue.waiting.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A piece of something numbered.
    #[derive(Debug, PartialEq)]
    struct Piece(u32, Vec<u8>);

    impl Message for Piece {
        fn holds(&self) -> usize {
            self.1.capacity()
        }

        fn join(&mut self, next: Piece) -> Option<Piece> {
            if self.0 != next.0 || self.1.len() + next.1.len() > 10 {
                return Some(next);
            }
            self.1.extend(next.1);
            None
        }

        fn gives_back(&self) -> Option<u32> {
            Some(self.0)
        }
    }

    fn piece(of: u32, length: usize) -> Piece {
        Piece(of, vec![0; length])
    }

    #[test]
    fn pieces_that_belong_together_are_joined_and_nothing_changes_its_place() {
        let mut waiting = Waiting::new();
        for (of, length) in [(1, 4), (1, 6), (1, 1), (2, 3), (1, 2)] {
            waiting.add(piece(of, length));
        }
        let all: Vec<_> = std::iter::from_fn(|| waiting.next()).collect();
        assert_eq!(all, [piece(1, 10), piece(1, 1), piece(2, 3), piece(1, 2)]);
        assert_eq!(waiting.memory, 0);
    }

    #[test]
    fn pieces_that_cannot_be_joined_count_with_what_they_take_beside_their_bytes() {
        let mut waiting = Waiting::new();
        let mut added = 0;
        // Two in turn, each one byte.
        while !waiting.is_too_much() {
            waiting.add(piece(added % 2, 1));
            added += 1;
        }
        let each = 2 * size_of::<Piece>() + PIECE;
        assert!(added as usize <= MOST_UNREAD / each + 1, "{added}");
        assert_eq!(waiting.next(), None);
        waiting.add(piece(1, 1));
        assert!(waiting.is_too_much() && waiting.next().is_none());
    }

    #[test]
    fn what_is_dropped_or_taken_counts_no_more() {
        let mut waiting = Waiting::new();
        waiting.add(piece(1, 9));
        waiting.add(piece(2, 9));
        waiting.keep_only(|piece| piece.0 == 2);
        assert_eq!(waiting.memory, Waiting::cost(&piece(2, 9)));
        assert_eq!(waiting.take(), [piece(2, 9)]);
        assert_eq!(waiting.memory, 0);
    }

    #[test]
    fn memory_is_given_back_once_until_that_was_sent() {
        let outgoing = Outgoing::new();
        outgoing.give_back(piece(1, 0));
        outgoing.give_back(piece(1, 0));
        outgoing.give_back(piece(2, 0));
        // The first is sent, but by now it is about the size before.
        assert_eq!(outgoing.next(), Some(piece(1, 0)));
        outgoing.give_back(piece(2, 0));
        assert_eq!(outgoing.next(), Some(piece(2, 0)));
        outgoing.give_back(piece(2, 0));
        outgoing.close();
        assert_eq!(outgoing.next(), Some(piece(2, 0)));
        assert_eq!(outgoing.next(), None);
    }

    #[test]
    fn after_it_was_closed_nothing_is_added() {
        let outgoing = Outgoing::new();
        assert!(outgoing.add(piece(1, 1)));
        outgoing.drop_all();
        assert!(outgoing.add(piece(1, 1)));
        assert_eq!(outgoing.next(), None);
    }
}
