//! The network program's loop: the browser says what to ask for, it asks, and sends
//! back what servers answer, in pieces. It decides nothing about what is fetched; that
//! is up to the browser's rules (`request-rules`).
//!
//! The loop knows nothing about Windows, so it is tested on every system. It waits for
//! nobody but the browser: each request runs on a thread of its own, so a slow server
//! never keeps it from answering "are you still there?".

#[cfg(feature = "misbehave")]
pub mod misbehave;

use fetching::{Cancel, Fetcher};
use page_bridge::network::{
    message::{FromNetwork, ReadError, Reader, ToNetwork, Writer, send},
    session::WINDOW,
};
use request_rules::{Failure, Request};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

/// Why the loop ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    /// The browser asked it to close, or closed its end between messages.
    Closed,
    /// The browser sent something no browser sends.
    BadMessage,
    /// A pipe failed.
    Broken,
}

impl Exit {
    pub fn code(&self) -> i32 {
        match self {
            Exit::Closed => 0,
            Exit::BadMessage => 3,
            Exit::Broken => 4,
        }
    }
}

/// Makes what fetches over connections of its own.
pub type NewFetcher = Box<dyn Fn() -> Result<Fetcher, Failure> + Send + Sync>;

/// Runs the network process until the browser closes it. `refused` is the error opening
/// the file it must not open, which the browser checks before it asks for anything.
pub fn serve(
    process: u32,
    refused: u32,
    input: &mut impl Read,
    output: impl Write + Send + 'static,
    new_fetcher: NewFetcher,
) -> Exit {
    let shared = Arc::new(Shared {
        browser: Browser::new(process, output),
        under_way: Mutex::default(),
        new_fetcher,
    });
    let exit = run(process, refused, input, &shared);
    for request in lock(&shared.under_way).values() {
        request.stop();
    }
    exit
}

fn run(process: u32, refused: u32, input: &mut impl Read, shared: &Arc<Shared>) -> Exit {
    if shared
        .browser
        .say(&FromNetwork::Started { refused })
        .is_err()
    {
        return Exit::Broken;
    }
    let mut reader = Reader::new(process);
    let mut connections: HashMap<u64, Arc<Connections>> = HashMap::new();
    loop {
        let message = match reader.from_browser(input) {
            Ok(message) => message,
            Err(ReadError::Closed) => return Exit::Closed,
            Err(ReadError::Refused(_)) => return Exit::BadMessage,
            Err(ReadError::Io(_)) => return Exit::Broken,
        };
        match message {
            ToNetwork::Ask {
                id,
                connections: number,
                request,
            } => {
                let over = connections.entry(number).or_default();
                if shared.start(id, number, over, request).is_err() {
                    return Exit::Broken;
                }
            }
            // The last message about the request may have crossed these two.
            ToNetwork::GoOn { id } => {
                if let Some(request) = lock(&shared.under_way).get(&id) {
                    request.go_on();
                }
            }
            ToNetwork::Stop { id } => {
                if let Some(request) = lock(&shared.under_way).get(&id) {
                    request.stop();
                }
            }
            ToNetwork::Forget {
                connections: number,
            } => {
                // Those of requests that are ending are closed once the last has ended.
                connections.remove(&number);
                let under_way = lock(&shared.under_way);
                for request in under_way.values().filter(|r| r.connections == number) {
                    request.stop();
                }
            }
            ToNetwork::Ping { number } => {
                let answer = FromNetwork::StillHere { number };
                if shared.browser.say(&answer).is_err() {
                    return Exit::Broken;
                }
            }
            ToNetwork::Close => return Exit::Closed,
        }
    }
}

/// What all requests share.
struct Shared {
    browser: Browser,
    under_way: Mutex<HashMap<u64, Arc<UnderWay>>>,
    new_fetcher: NewFetcher,
}

/// The pipe to the browser. Its messages are numbered, so they are written and sent one
/// at a time.
struct Browser(Mutex<(Writer, Box<dyn Write + Send>)>);

impl Browser {
    fn new(process: u32, output: impl Write + Send + 'static) -> Browser {
        Browser(Mutex::new((Writer::new(process), Box::new(output))))
    }

    fn say(&self, message: &FromNetwork) -> io::Result<()> {
        let (writer, output) = &mut *lock(&self.0);
        send(output, &writer.to_browser(message))
    }
}

/// The connections that some requests may share. What fetches over them is made by the
/// first request's thread, because that reads this computer's certificates.
#[derive(Default)]
struct Connections(Mutex<Option<Arc<Fetcher>>>);

impl Connections {
    fn fetcher(&self, new: &NewFetcher) -> Result<Arc<Fetcher>, Failure> {
        let mut fetcher = lock(&self.0);
        if let Some(fetcher) = &*fetcher {
            return Ok(fetcher.clone());
        }
        let new = Arc::new(new()?);
        Ok(fetcher.insert(new).clone())
    }
}

/// A request whose last message was not sent.
struct UnderWay {
    connections: u64,
    cancel: Cancel,
    turn: Mutex<Turn>,
    changed: Condvar,
}

struct Turn {
    /// How many more pieces the browser has room for.
    room: u32,
    stopped: bool,
}

impl UnderWay {
    fn go_on(&self) {
        let mut turn = lock(&self.turn);
        turn.room = turn.room.saturating_add(1);
        self.changed.notify_all();
    }

    fn stop(&self) {
        lock(&self.turn).stopped = true;
        self.changed.notify_all();
        self.cancel.cancel();
    }

    /// Waits until the browser has room for another piece.
    fn wait_for_room(&self) -> Result<(), Failure> {
        let waiting = |turn: &mut Turn| turn.room == 0 && !turn.stopped;
        let turn = self.changed.wait_while(lock(&self.turn), waiting);
        let mut turn = turn.unwrap_or_else(PoisonError::into_inner);
        if turn.stopped {
            return Err(Failure::Ended);
        }
        turn.room -= 1;
        Ok(())
    }
}

impl Shared {
    fn start(
        self: &Arc<Shared>,
        id: u64,
        number: u64,
        over: &Arc<Connections>,
        request: Request,
    ) -> io::Result<()> {
        let under_way = Arc::new(UnderWay {
            connections: number,
            cancel: Cancel::default(),
            turn: Mutex::new(Turn {
                room: WINDOW,
                stopped: false,
            }),
            changed: Condvar::new(),
        });
        lock(&self.under_way).insert(id, under_way.clone());
        let (shared, over) = (self.clone(), over.clone());
        let asking = thread::Builder::new().name("request".to_owned());
        let started = asking.spawn(move || {
            let end = match shared.ask(id, &under_way, &over, &request) {
                Ok(end) => end,
                // Nobody listens any more; the loop finds that out by itself.
                Err(_) => return,
            };
            // Its connections close now if they were forgotten and it was the last.
            drop(over);
            shared.end(id, &end);
        });
        if started.is_err() {
            let failure = Failure::NoConnection;
            self.browser.say(&FromNetwork::Failed { id, failure })?;
            lock(&self.under_way).remove(&id);
        }
        Ok(())
    }

    fn end(&self, id: u64, last: &FromNetwork) {
        lock(&self.under_way).remove(&id);
        let _ = self.browser.say(last);
    }

    /// Sends the request and passes the answer on. Gives the last message about it, or
    /// an error if the browser is gone.
    fn ask(
        &self,
        id: u64,
        under_way: &UnderWay,
        over: &Connections,
        request: &Request,
    ) -> io::Result<FromNetwork> {
        let failed = |failure| Ok(FromNetwork::Failed { id, failure });
        let fetcher = match over.fetcher(&self.new_fetcher) {
            Ok(fetcher) => fetcher,
            Err(failure) => return failed(failure),
        };
        let (answer, mut contents) = match fetcher.fetch(request, &under_way.cancel) {
            Ok(answered) => answered,
            Err(failure) => return failed(failure),
        };
        if !FromNetwork::has_room_for(&answer) {
            return failed(Failure::LongHeaders);
        }
        self.browser.say(&FromNetwork::Answered { id, answer })?;
        loop {
            // Before reading, so that a server is not asked for what nobody has room for.
            if let Err(failure) = under_way.wait_for_room() {
                return failed(failure);
            }
            match contents.next_piece() {
                Ok(Some(piece)) => {
                    let bytes = piece.to_vec();
                    self.browser.say(&FromNetwork::Piece { id, bytes })?;
                }
                Ok(None) => return Ok(FromNetwork::Whole { id }),
                Err(failure) => return failed(failure),
            }
        }
    }
}

/// Another thread that panicked has ended the process already.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
