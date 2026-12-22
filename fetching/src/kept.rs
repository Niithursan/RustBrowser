//! What one [`Fetcher`](crate::Fetcher) keeps for later requests, and for how long:
//! connections that no request uses, and what TLS remembers of servers.
//!
//! `ureq` holds the connections themselves, but closes old ones only when the next
//! request comes. A server could tell from them for how long a tab stays open.

use rustls::NamedGroup;
use rustls::client::{ClientSessionStore, Tls12ClientSessionValue, Tls13ClientSessionValue};
use rustls::pki_types::ServerName;
use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};
use ureq::unversioned::transport::ShutdownHandle;

/// The most things remembered of all servers together. A server chooses how many it
/// sends, and how long they are.
const MOST_REMEMBERED: usize = 64;

pub struct Kept {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    /// How long anything is kept without being used.
    longest: Duration,
    unused: Vec<(Instant, Weak<dyn ShutdownHandle>)>,
    /// The oldest first.
    remembered: VecDeque<(Instant, ServerName<'static>, Memory)>,
    /// A thread closes and forgets what is too old. There is one only while there is
    /// something to wait for.
    watched: bool,
    /// Nothing is kept any more.
    over: bool,
}

/// What TLS remembers of one connection.
enum Memory {
    Group(NamedGroup),
    Tls12(Tls12ClientSessionValue),
    /// To be used once.
    Tls13(Tls13ClientSessionValue),
}

impl Kept {
    pub fn new(longest: Duration) -> Arc<Kept> {
        Arc::new(Kept {
            state: Mutex::new(State {
                longest,
                unused: Vec::new(),
                remembered: VecDeque::new(),
                watched: false,
                over: false,
            }),
            changed: Condvar::new(),
        })
    }

    #[cfg(feature = "test-server")]
    pub fn keep_for(&self, longest: Duration) {
        self.state().longest = longest;
    }

    /// No request uses this connection from now on.
    pub fn unused(self: &Arc<Self>, connection: &Weak<dyn ShutdownHandle>) {
        let mut state = self.state();
        let known = |(_, other): &(Instant, Weak<_>)| other.ptr_eq(connection);
        if !state.unused.iter().any(known) {
            state.unused.push((Instant::now(), connection.clone()));
            self.watch(state);
        }
    }

    /// A request uses this connection.
    pub fn used(&self, connection: &Weak<dyn ShutdownHandle>) {
        let mut state = self.state();
        state.unused.retain(|(_, other)| !other.ptr_eq(connection));
    }

    /// Closes the connections that no request uses, and forgets everything.
    pub fn end(&self) {
        let mut state = self.state();
        state.over = true;
        state.drop_old();
        self.changed.notify_all();
    }

    fn remember(self: &Arc<Self>, server: ServerName<'static>, memory: Memory) {
        let mut state = self.state();
        if state.remembered.len() == MOST_REMEMBERED {
            state.remembered.pop_front();
        }
        state.remembered.push_back((Instant::now(), server, memory));
        self.watch(state);
    }

    /// The newest that fits, if it is not too old.
    fn recall<T>(
        &self,
        server: &ServerName<'_>,
        which: impl Fn(&Memory) -> Option<T>,
    ) -> Option<T> {
        let mut state = self.state();
        state.drop_old();
        let mut newest = state.remembered.iter().rev();
        newest.find_map(|(_, other, memory)| (other == server).then(|| which(memory))?)
    }

    fn forget(&self, server: &ServerName<'_>, which: fn(&Memory) -> bool) {
        let remembered = &mut self.state().remembered;
        remembered.retain(|(_, other, memory)| other != server || !which(memory));
    }

    /// Sees to it that what was just kept goes in time.
    fn watch(self: &Arc<Self>, mut state: MutexGuard<'_, State>) {
        if state.over {
            return state.drop_old();
        }
        if state.watched {
            return;
        }
        let kept = self.clone();
        let watching = thread::Builder::new().name("kept connections".to_owned());
        state.watched = watching.spawn(move || kept.drop_in_time()).is_ok();
        if !state.watched {
            // Better nothing than for too long.
            state.drop_all();
        }
    }

    fn drop_in_time(&self) {
        let mut state = self.state();
        while let Some(next) = state.next_too_old() {
            let left = next.saturating_duration_since(Instant::now());
            let waited = self.changed.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
            state.drop_old();
        }
        state.watched = false;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn drop_old(&mut self) {
        if self.over {
            return self.drop_all();
        }
        let (now, longest) = (Instant::now(), self.longest);
        let is_old = |since: Instant| now.duration_since(since) >= longest;
        self.remembered.retain(|(since, ..)| !is_old(*since));
        self.unused.retain(|(since, connection)| {
            let connection = connection.upgrade().filter(|_| is_old(*since));
            if let Some(connection) = &connection {
                connection.shutdown();
            }
            connection.is_none()
        });
        self.unused
            .retain(|(_, connection)| connection.strong_count() > 0);
    }

    fn drop_all(&mut self) {
        self.remembered.clear();
        for (_, connection) in self.unused.drain(..) {
            if let Some(connection) = connection.upgrade() {
                connection.shutdown();
            }
        }
    }

    /// When the first of all will be too old.
    fn next_too_old(&self) -> Option<Instant> {
        let remembered = self.remembered.iter().map(|(since, ..)| *since);
        let unused = self.unused.iter().map(|(since, _)| *since);
        let oldest = remembered.chain(unused).min()?;
        Some(oldest + self.longest)
    }
}

impl fmt::Debug for Kept {
    /// Without what TLS remembers, which is secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kept").finish_non_exhaustive()
    }
}

/// For `rustls`, which asks it before each new connection.
#[derive(Debug)]
pub struct Sessions(pub Arc<Kept>);

impl ClientSessionStore for Sessions {
    fn set_kx_hint(&self, server: ServerName<'static>, group: NamedGroup) {
        self.0
            .forget(&server, |memory| matches!(memory, Memory::Group(_)));
        self.0.remember(server, Memory::Group(group));
    }

    fn kx_hint(&self, server: &ServerName<'_>) -> Option<NamedGroup> {
        self.0.recall(server, |memory| match memory {
            Memory::Group(group) => Some(*group),
            _ => None,
        })
    }

    fn set_tls12_session(&self, server: ServerName<'static>, session: Tls12ClientSessionValue) {
        self.remove_tls12_session(&server);
        self.0.remember(server, Memory::Tls12(session));
    }

    fn tls12_session(&self, server: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        self.0.recall(server, |memory| match memory {
            Memory::Tls12(session) => Some(session.clone()),
            _ => None,
        })
    }

    fn remove_tls12_session(&self, server: &ServerName<'static>) {
        self.0
            .forget(server, |memory| matches!(memory, Memory::Tls12(_)));
    }

    fn insert_tls13_ticket(&self, server: ServerName<'static>, ticket: Tls13ClientSessionValue) {
        self.0.remember(server, Memory::Tls13(ticket));
    }

    fn take_tls13_ticket(&self, server: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        let mut state = self.0.state();
        state.drop_old();
        let newest = state.remembered.iter().rposition(|(_, other, memory)| {
            other == server && matches!(memory, Memory::Tls13(_))
        })?;
        match state.remembered.remove(newest)? {
            (_, _, Memory::Tls13(ticket)) => Some(ticket),
            _ => None,
        }
    }
}
