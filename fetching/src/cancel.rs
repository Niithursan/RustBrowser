//! Ending one request from another thread, and what its parts tell each other.

use crate::Answered;
use request_rules::{CertificateProblem, Failure};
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
    /// To whoever waits for the answer. Gone once its thread is.
    waiting: Option<Weak<SyncSender<Answered>>>,
    /// The connection while it is used for this request, and not longer: the next one
    /// over it is another's.
    connection: Option<Weak<dyn ShutdownHandle>>,
    /// Its server's certificate is being checked, or was not found to be good.
    certificate_in_doubt: bool,
    /// No other request may use its connection.
    last_of_connection: bool,
}

impl Cancel {
    /// The connection is closed. A name lookup, connecting to one address and this
    /// computer's check of a certificate end only by themselves, but then nothing more is
    /// contacted or sent.
    pub fn cancel(&self) {
        let mut state = self.state();
        state.cancelled = true;
        if let Some(waiting) = state.waiting.take().and_then(|waiting| waiting.upgrade()) {
            // If there is an answer already, its contents will say so.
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

    /// An answer is waited for. Fails if nobody wants one any more.
    pub(crate) fn waiting(&self, waiting: Weak<SyncSender<Answered>>) -> Result<(), Failure> {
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

    pub(crate) fn doubts_certificate(&self, doubts: bool) {
        self.state().certificate_in_doubt = doubts;
    }

    /// Why there was no answer in time.
    pub(crate) fn why_too_late(&self) -> Failure {
        if self.state().certificate_in_doubt {
            // It may be a bad one, and what is said about those offers no way around it.
            Failure::Certificate(CertificateProblem::Other)
        } else {
            Failure::NoAnswer
        }
    }

    /// Its connection is not kept for another request.
    pub(crate) fn is_last_of_connection(&self) {
        self.state().last_of_connection = true;
    }

    pub(crate) fn keeps_connection(&self) -> bool {
        !self.state().last_of_connection
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
