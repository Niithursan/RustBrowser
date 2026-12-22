//! Ending one request from another thread.

use crate::Part;
use request_rules::Failure;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use ureq::unversioned::transport::ShutdownHandle;

/// Ends the one request it is given to, whatever that is doing. Whoever waits for its
/// answer or its contents then gets [`Failure::Ended`] at once.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    cancelled: bool,
    /// To whoever waits for the answer or its contents. Gone once their thread is.
    waiting: Option<Weak<SyncSender<Result<Part, Failure>>>>,
    /// The connection while it is used for this request, and not longer: the next one
    /// over it is another's.
    connection: Option<Weak<dyn ShutdownHandle>>,
}

impl Cancel {
    /// The connection is closed. The request's thread may live on for a while: looking up
    /// a name, connecting, this computer's check of a certificate and on Windows waiting
    /// for a server that says nothing end only by themselves. Then nothing more is
    /// contacted, sent or read.
    pub fn cancel(&self) {
        let mut state = self.state();
        state.cancelled = true;
        if let Some(waiting) = state.waiting.take().and_then(|waiting| waiting.upgrade()) {
            // If there is no room, something has arrived, so nobody has to be woken.
            let _ = waiting.try_send(Err(Failure::Ended));
        }
        let connection = state.connection.take();
        if let Some(connection) = connection.and_then(|connection| connection.upgrade()) {
            connection.shutdown();
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.state().cancelled
    }

    /// An answer and its contents are waited for. Fails if nobody wants one any more.
    pub(crate) fn waiting(
        &self,
        waiting: Weak<SyncSender<Result<Part, Failure>>>,
    ) -> Result<(), Failure> {
        let mut state = self.state();
        if state.cancelled {
            return Err(Failure::Ended);
        }
        state.waiting = Some(waiting);
        Ok(())
    }

    /// The request uses this connection from now on. Fails if it has ended.
    pub(crate) fn uses(&self, connection: Weak<dyn ShutdownHandle>) -> Result<(), Failure> {
        let mut state = self.state();
        if state.cancelled {
            return Err(Failure::Ended);
        }
        state.connection = Some(connection);
        Ok(())
    }

    /// The request is done with its connection.
    pub(crate) fn lets_go(&self) {
        self.state().connection = None;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
