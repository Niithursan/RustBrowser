//! A browser with nothing but a network process.
#![allow(dead_code, reason = "each test program needs a part of it")]

use network_program::misbehave::Misbehaviour;
use page_bridge::{
    network::host::{Asked, Event, Network},
    windows::{Launcher, Lockdown, Program},
};
use request_rules::{Answer, Connections, Failure, Load, Loader, Request, Rules, Step};
use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use web_address::WebAddress;

pub const WAIT: Duration = Duration::from_secs(30);

pub fn launcher() -> Launcher {
    let lockdown = match std::env::var("PAGE_LOCKDOWN").as_deref() {
        Ok("appcontainer") => Lockdown::AppContainer,
        _ => Lockdown::Lpac,
    };
    let program = Path::new(env!("CARGO_BIN_EXE_rust-browser-network"));
    Launcher::new(lockdown, &[(Program::Network, program)]).unwrap()
}

/// Whose network process misbehaves in this way.
pub fn launcher_that(how: Misbehaviour) -> Launcher {
    let mut launcher = launcher();
    launcher.misbehave(how.name());
    launcher
}

/// The connections of a new tab, which only the rules give out.
pub fn connections() -> Connections {
    let mut loader = Loader::new(Rules::new("0.0.0"));
    let address = WebAddress::parse("https://a.example/").unwrap();
    loader.open(&address, Load::Open, std::time::Instant::now());
    match loader.next_step() {
        Some(Step::Ask { connections, .. }) => connections,
        other => panic!("{other:?}"),
    }
}

pub struct Browser {
    pub launcher: Launcher,
    pub network: Network,
    /// The one tab.
    connections: Connections,
    woken: Receiver<()>,
    /// Answers nobody has waited for yet.
    answers: Vec<(Asked, Result<Answer, Failure>)>,
    /// What arrived of their contents, and whether that is all.
    arrived: Vec<(Asked, Vec<u8>, bool)>,
}

impl Browser {
    pub fn new(launcher: Launcher) -> Browser {
        let (wake, woken) = mpsc::channel();
        let wake = Arc::new(move || {
            let _ = wake.send(());
        });
        Browser {
            launcher,
            network: Network::new(wake),
            connections: connections(),
            woken,
            answers: Vec::new(),
            arrived: Vec::new(),
        }
    }

    pub fn ask(&mut self, host: &str, target: &str) -> Asked {
        self.ask_for(Request {
            host: host.to_owned(),
            target: target.to_owned(),
            headers: vec![("Host".to_owned(), host.to_owned())],
            new_connection: false,
        })
    }

    pub fn ask_for(&mut self, request: Request) -> Asked {
        self.network.ask(&self.launcher, self.connections, request)
    }

    /// Waits until the network process said something, or a second went by.
    pub fn pump(&mut self) -> Vec<Event> {
        let _ = self.woken.recv_timeout(WAIT);
        self.network.pump()
    }

    /// Looks whenever it is woken, for this long.
    pub fn look_for(&mut self, time: Duration) {
        let until = Instant::now() + time;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if self.woken.recv_timeout(left).is_ok() {
                assert_eq!(self.network.pump(), []);
            }
        }
    }

    /// Everything up to the end of the network process.
    pub fn until_ended(&mut self) -> Vec<Event> {
        let deadline = Instant::now() + WAIT;
        let mut events = Vec::new();
        while !matches!(events.last(), Some(Event::Ended(_))) {
            assert!(Instant::now() < deadline, "still running: {events:?}");
            events.extend(self.pump());
        }
        events
    }

    /// How the answer to this request starts, or why there is none.
    pub fn answer(&mut self, asked: Asked) -> Result<Answer, Failure> {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(at) = self.answers.iter().position(|(about, _)| *about == asked) {
                return self.answers.remove(at).1;
            }
            assert!(Instant::now() < deadline, "no answer");
            self.hear();
        }
    }

    fn hear(&mut self) {
        for event in self.pump() {
            match event {
                Event::Answered(about, answer) => {
                    self.answers.push((about, answer));
                    self.arrived.push((about, Vec::new(), false));
                }
                Event::Arrived(about, Ok(piece)) => {
                    let of = self.arrived.iter_mut().find(|(of, ..)| *of == about);
                    let (_, contents, whole) = of.expect("an answer before its contents");
                    match piece {
                        Some(piece) => contents.extend(piece),
                        None => *whole = true,
                    }
                    self.network.used(about);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// Everything that comes after an answer.
    pub fn contents(&mut self, asked: Asked) -> Option<Vec<u8>> {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            let whole = |(of, _, whole): &(Asked, Vec<u8>, bool)| *of == asked && *whole;
            if let Some(at) = self.arrived.iter().position(whole) {
                return Some(self.arrived.remove(at).1);
            }
            self.hear();
        }
        None
    }

    pub fn has_answer(&self, asked: Asked) -> bool {
        self.answers.iter().any(|(about, _)| *about == asked)
    }

    /// The tab is closed, and another one opened.
    pub fn forget(&mut self) {
        self.network.forget(self.connections);
        self.connections = connections();
    }

    pub fn failure(&mut self, asked: Asked) -> Failure {
        self.answer(asked).expect_err("an answer")
    }

    /// Orders an attack, and gives what came of it in words.
    pub fn order(&mut self, request: Request) -> String {
        let asked = self.ask_for(request);
        let answer = self.answer(asked).unwrap();
        // Its end is a message of its own, which whoever looks next does not expect.
        self.contents(asked).expect("the end of the answer");
        let [(_, result)] = &answer.headers[..] else {
            panic!("{answer:?}")
        };
        String::from_utf8(result.clone()).unwrap()
    }

    /// Orders an attack, and gives 0 if it worked, else the Windows error.
    pub fn try_to(&mut self, order: &str) -> u32 {
        let result = self.order(Request {
            host: String::new(),
            target: order.to_owned(),
            headers: Vec::new(),
            new_connection: false,
        });
        let number = result.strip_prefix(&format!("{order}: "));
        let number = number.and_then(|number| number.parse().ok());
        number.unwrap_or_else(|| panic!("{result}"))
    }
}
