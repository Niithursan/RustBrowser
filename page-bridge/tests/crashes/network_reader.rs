//! Reads what a network process that was taken over could say, the way the browser does:
//! the format's checks, what may come when, and then the rules for what is fetched. The
//! crash tests (page-bridge/tests/crashes.rs) and fuzzing (engine/fuzz/) share this.

use crate::messages::{PROCESS, with_headers};
use page_bridge::{
    network::{
        message::{FromNetwork, HEADER, MOST_PIECE, ReadError, Reader},
        session::{Outcome, Session, WINDOW},
    },
    session::ACCESS_DENIED,
};
use request_rules::{Failure, FileKind, Impossible, Load, Loader, RequestId, Rules, Step};
use std::collections::BTreeMap;
use std::time::Instant;
use web_address::WebAddress;

/// Reads the bytes twice: as they are, and as short messages whose headers are right.
pub fn network(bytes: &[u8]) {
    Browser::new().hear(bytes);
    Browser::new().hear(&with_headers(*b"RBnw", bytes));
}

/// A browser with one tab, which has asked for a page.
struct Browser {
    session: Session,
    loader: Loader,
    asked: u64,
    /// What the rules call each request.
    under_way: BTreeMap<u64, RequestId>,
}

impl Browser {
    fn new() -> Browser {
        let mut loader = Loader::new(Rules::new("0.0.0"));
        loader.open(&address("https://a.example/"), Load::Open, Instant::now());
        let mut browser = Browser {
            session: Session::new(),
            loader,
            asked: 0,
            under_way: BTreeMap::new(),
        };
        browser.go();
        browser.session.next_ping();
        browser
    }

    fn hear(&mut self, mut said: &[u8]) {
        let mut reader = Reader::new(PROCESS);
        // More than the most that may wait of all these requests cannot come.
        let mut pieces = 0;
        loop {
            let before = said.len();
            let message = match reader.from_network(&mut said) {
                Ok(message) => message,
                Err(ReadError::Refused(_) | ReadError::Closed | ReadError::Io(_)) => break,
            };
            assert!(before - said.len() >= HEADER);
            if let FromNetwork::Piece { bytes, .. } = &message {
                assert!((1..=MOST_PIECE).contains(&bytes.len()));
            }
            let started = self.session.confirmed();
            let done = match self.session.receive(message.clone()) {
                Outcome::Confirmed => {
                    let confirms = FromNetwork::Started {
                        refused: ACCESS_DENIED,
                    };
                    assert!(!started && message == confirms);
                    Ok(())
                }
                Outcome::StillHere | Outcome::Late => Ok(()),
                Outcome::Answered(id, answer) => {
                    assert!(started && answer != Err(Failure::Ended));
                    let request = self.request(id, answer.is_err());
                    let answer = answer.as_ref().map_err(|failure| *failure);
                    self.loader.answered(request, answer)
                }
                Outcome::Arrived(id, contents) => {
                    assert!(started && contents != Err(Failure::Ended));
                    pieces += u32::from(matches!(contents, Ok(Some(_))));
                    assert!(pieces <= WINDOW * self.asked as u32);
                    let request = self.request(id, !matches!(contents, Ok(Some(_))));
                    let contents = contents.as_ref().map(Option::as_deref);
                    self.loader
                        .arrived(request, contents.map_err(|failure| *failure))
                }
                Outcome::Stop(_) => break,
            };
            // The browser would end the process for this.
            if done == Err(Impossible) {
                break;
            }
            self.go();
        }
        let failed = self.session.all_failed();
        assert_eq!(failed.len(), self.under_way.len(), "{failed:?}");
        let after = self.session.receive(FromNetwork::StillHere { number: 1 });
        assert!(matches!(after, Outcome::Stop(_)));
    }

    /// What the rules call this request, which has ended if it is `over`.
    fn request(&mut self, id: u64, over: bool) -> RequestId {
        let request = match over {
            true => self.under_way.remove(&id),
            false => self.under_way.get(&id).copied(),
        };
        request.expect("about nothing that was asked for")
    }

    /// Does what the rules say. Every page wants a style sheet and a picture.
    fn go(&mut self) {
        while let Some(step) = self.loader.next_step() {
            match step {
                Step::Ask {
                    id,
                    connections,
                    request,
                    ..
                } => {
                    assert!(!request.host.is_empty() && request.target.starts_with('/'));
                    self.asked += 1;
                    self.session.ask(self.asked, connections.number());
                    self.under_way.insert(self.asked, id);
                }
                Step::End(ended) => {
                    let id = self.under_way.iter().find(|(_, id)| **id == ended);
                    let id = *id.expect("ended twice").0;
                    self.under_way.remove(&id);
                    assert!(self.session.stop(id));
                }
                Step::Page { .. } => {
                    for (file, kind) in [("s", FileKind::StyleSheet), ("p", FileKind::Picture)] {
                        let file = address(&format!("https://b.example/{file}"));
                        self.loader.want(&file, kind).unwrap();
                    }
                }
                _ => {}
            }
        }
    }
}

fn address(address: &str) -> WebAddress {
    WebAddress::parse(address).unwrap()
}
