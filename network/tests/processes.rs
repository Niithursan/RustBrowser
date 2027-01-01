//! The real network program in its lockdown, started by the browser's side of it. It is
//! asked for nothing on the internet here: `loop.rs` has a server, and
//! `certificates.rs` what may visit real ones.
//!
//! Runs in the full lockdown (LPAC). GitHub's machines cannot start a process in it, so
//! with `PAGE_LOCKDOWN=appcontainer` this runs in a standard AppContainer.
#![cfg(windows)]

mod common;

use common::{Browser, WAIT, launcher, launcher_that};
use network_program::misbehave::{ALL_THERE_IS_ROOM_FOR, BEGUN, Misbehaviour, TEST_ONLY_MODES};
use page_bridge::{
    network::{
        host::{Event, HANG, Stop},
        session::{LONGEST_SILENCE, WINDOW},
    },
    windows::{Hole, Program, attack},
};
use request_rules::Failure;
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, ToSocketAddrs, UdpSocket},
    path::Path,
    process::Command,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const MIB: u64 = 1 << 20;

#[test]
fn it_starts_with_the_first_request_and_there_is_only_one() {
    let mut browser = Browser::new(launcher());
    assert!(!browser.network.is_running());
    // It looks names up, and judges where they lead.
    let first = browser.ask("nothing.invalid", "/");
    let here = browser.ask("127.0.0.1", "/");
    let process = browser.network.id_for_tests();
    assert_eq!(browser.failure(first), Failure::NameNotFound);
    assert_eq!(browser.failure(here), Failure::NotPublic);
    let again = browser.ask("nothing.invalid", "/");
    assert_eq!(browser.failure(again), Failure::NameNotFound);
    assert_eq!(browser.network.id_for_tests(), process);

    browser.network.close();
    assert!(!browser.network.is_running());
    assert_eq!(browser.network.pump(), []);
    let next = browser.ask("127.0.0.1", "/");
    assert_ne!(browser.network.id_for_tests(), process);
    assert_eq!(browser.failure(next), Failure::NotPublic);
}

#[test]
fn every_start_gets_a_new_container_that_is_gone_before_it_runs() {
    let mut browser = Browser::new(launcher());
    let mut containers = Vec::new();
    for _ in 0..2 {
        browser.ask("127.0.0.1", "/");
        let container = browser.network.container_for_tests().clone();
        assert!(container.name.starts_with("RustBrowser.Network."));
        assert!(!container.folder.exists(), "{container:?}");
        containers.push(container);
        browser.network.close();
    }
    assert_ne!(containers[0].sid, containers[1].sid);
    assert_ne!(containers[0].name, containers[1].name);
}

#[test]
fn with_a_permission_missing_or_one_too_many_nothing_opens() {
    let mut browser = Browser::new(launcher());
    let holes = (0..4).map(|which| (Hole::PermissionMissing(which), "a permission is missing"));
    let added = (Hole::PermissionAdded, "has a permission too many");
    for (hole, step) in holes.chain([added]) {
        browser.launcher.make_hole(Some(hole));
        let asked = browser.ask("127.0.0.1", "/");
        assert!(!browser.network.is_running(), "{hole:?}: started");
        let events = browser.until_ended();
        let [
            Event::Answered(about, Err(Failure::ProcessEnded)),
            Event::Ended(Stop::Lockdown(why)),
        ] = &events[..]
        else {
            panic!("{hole:?}: {events:?}")
        };
        assert_eq!(*about, asked);
        assert!(why.contains(step), "{hole:?}: {why}");
    }
    // Only then is it asked for something again.
    browser.launcher.make_hole(None);
    let asked = browser.ask("127.0.0.1", "/");
    assert_eq!(browser.failure(asked), Failure::NotPublic);
}

/// The checks are the page process's too; this shows that they are made for this one.
#[test]
fn with_a_restriction_missing_nothing_opens() {
    let mut browser = Browser::new(launcher());
    for (hole, step) in [
        (Hole::Windows, "Win32k not disabled"),
        (Hole::NewCode, "may make code"),
        (Hole::NewCodeInThreads, "may make code"),
        (
            Hole::RemoteLibraries,
            "may load libraries from other computers",
        ),
        (Hole::LowLibraries, "may load libraries others can write"),
        (Hole::ExtensionPoints, "others may add code to it"),
    ] {
        browser.launcher.make_hole(Some(hole));
        browser.ask("127.0.0.1", "/");
        assert!(!browser.network.is_running(), "{hole:?}: started");
        let events = browser.until_ended();
        let Some(Event::Ended(Stop::Lockdown(why))) = events.last() else {
            panic!("{hole:?}: {events:?}")
        };
        assert!(why.contains(step), "{hole:?}: {why}");
    }
}

#[test]
fn it_makes_no_code_and_loads_no_library_that_others_could_write() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let libraries = attack::Libraries::new().unwrap();
    let low = format!("library {}", libraries.low().display());
    for order in ["code x", &low] {
        assert_eq!(attack::attack(order), Some(0), "{order}: nobody could");
    }
    // Windows' code for just this.
    assert_eq!(browser.try_to("code x"), 1655);
    // The same library loads where only its owner can write it.
    let ordinary = format!("library {}", libraries.ordinary().display());
    assert_eq!(browser.try_to(&ordinary), 0);
    assert_eq!(browser.try_to(&low), 5);
}

/// The file it must not open is open to every container.
#[test]
fn a_file_it_can_open_is_noticed_and_nothing_is_answered() {
    let mut browser = Browser::new(launcher());
    for group in ["*S-1-15-2-1:(R)", "*S-1-15-2-2:(R)"] {
        let mut icacls = Command::new("icacls");
        let file = browser.launcher.sentinel();
        let done = icacls.arg(file).args(["/grant", group]).output().unwrap();
        assert!(done.status.success());
    }
    // Had it been asked, it would have refused this as `NotPublic`.
    let asked = browser.ask("127.0.0.1", "/");
    let events = browser.until_ended();
    let [
        Event::Answered(about, Err(Failure::ProcessEnded)),
        Event::Ended(Stop::Lockdown(_)),
    ] = &events[..]
    else {
        panic!("{events:?}")
    };
    assert_eq!(*about, asked);
}

#[test]
fn contents_arrive_whole_and_in_order() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let asked = browser.ask("a.example", ALL_THERE_IS_ROOM_FOR);
    browser.answer(asked).unwrap();
    let contents = browser.contents(asked).unwrap();
    assert_eq!(contents.len(), WINDOW as usize * 64 * 1024);
    let numbers = contents.chunks(64 * 1024).zip(0..);
    for (piece, number) in numbers {
        assert!(piece.iter().all(|&byte| byte == number), "{number}");
    }
}

#[test]
fn a_tab_that_is_forgotten_hears_nothing_more() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    // Nobody answers there, so this takes two seconds.
    let slow = browser.ask("a.example", "connect 192.0.2.1:80");
    browser.forget();
    browser.look_for(Duration::from_secs(3));
    assert_ne!(browser.try_to("connect 192.0.2.1:80"), 0);
    assert!(!browser.has_answer(slow));
}

/// The browser does not stand still while it waits to learn why the process ended.
#[test]
fn a_process_that_hangs_up_and_stays_holds_nobody_up() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::HangsUp));
    browser.ask("a.example", "/");
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < deadline);
        let since = Instant::now();
        let events = browser.network.pump();
        assert!(since.elapsed() < Duration::from_millis(500), "{events:?}");
        if let Some(Event::Ended(why)) = events.last() {
            assert_eq!(*why, Stop::Crashed { code: None });
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Some of what it says is impossible only by the rules (`request_rules::Loader`).
#[test]
fn it_is_ended_for_what_the_rules_find_impossible() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let asked = browser.ask("a.example", "connect 192.0.2.1:80");
    browser.network.impossible("two answers");
    let expected = [
        Event::Answered(asked, Err(Failure::ProcessEnded)),
        Event::Ended(Stop::BadMessage("two answers".to_owned())),
    ];
    assert_eq!(browser.until_ended(), expected);
    assert!(!browser.network.is_running());
}

/// Makes two requests to a process that misbehaves in this way, and gives why it ended.
/// Both have failed by then.
fn stopped_by(how: Misbehaviour) -> Stop {
    let mut browser = Browser::new(launcher_that(how));
    let mut asked = vec![
        browser.ask("a.example", "/1"),
        browser.ask("a.example", "/2"),
    ];
    let mut events = browser.until_ended();
    let Some(Event::Ended(why)) = events.pop() else {
        panic!("{events:?}")
    };
    // Each fails exactly once, and only because the process has ended.
    for event in events {
        match event {
            Event::Answered(about, Err(failure)) | Event::Arrived(about, Err(failure)) => {
                assert_eq!(failure, Failure::ProcessEnded);
                let place = asked.iter().position(|asked| *asked == about);
                asked.remove(place.expect("failed twice"));
            }
            Event::Arrived(about, Ok(None)) => asked.retain(|asked| *asked != about),
            Event::Answered(_, Ok(_)) | Event::Arrived(_, Ok(Some(_))) => {}
            Event::Ended(_) => panic!("ended twice"),
        }
    }
    assert_eq!(asked, [], "{how:?}: not said to have failed");
    assert!(!browser.network.is_running());
    why
}

#[test]
fn a_message_that_no_correct_network_process_sends_ends_it() {
    let bad = |what: &str| Stop::BadMessage(what.to_owned());
    for (how, why) in [
        (Misbehaviour::Early, bad("before it started")),
        (Misbehaviour::BadMessage, bad("BadValue")),
        (Misbehaviour::OutOfOrder, bad("OutOfOrder")),
        (
            Misbehaviour::ContentsFirst,
            bad("contents before their answer"),
        ),
        (
            Misbehaviour::Late,
            bad("about a request that is not under way"),
        ),
        (Misbehaviour::Oversized, bad("TooLong")),
        (
            Misbehaviour::TooMuch,
            bad("more contents than there was room for"),
        ),
    ] {
        assert_eq!(stopped_by(how), why, "{how:?}");
    }
}

#[test]
fn a_crash_fails_what_was_under_way_and_the_next_request_starts_another() {
    let how = Misbehaviour::Crash;
    assert!(matches!(stopped_by(how), Stop::Crashed { code: Some(_) }));

    let mut browser = Browser::new(launcher());
    let asked = browser.ask("127.0.0.1", "/");
    assert_eq!(browser.failure(asked), Failure::NotPublic);
    let process = browser.network.id_for_tests();
    browser.network.kill_for_tests();
    let events = browser.until_ended();
    assert!(
        matches!(&events[..], [Event::Ended(Stop::Crashed { .. })]),
        "{events:?}"
    );
    // By itself it does not come back.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(browser.network.pump(), []);
    assert!(!browser.network.is_running());
    let asked = browser.ask("127.0.0.1", "/");
    assert_ne!(browser.network.id_for_tests(), process);
    assert_eq!(browser.failure(asked), Failure::NotPublic);
}

#[test]
fn it_is_ended_when_it_does_not_answer_for_5_seconds() {
    for how in [Misbehaviour::NeverStarts, Misbehaviour::Hang] {
        let since = Instant::now();
        assert_eq!(stopped_by(how), Stop::Hung, "{how:?}");
        let took = since.elapsed();
        assert!(took >= HANG && took < HANG * 2, "{how:?}: {took:?}");
    }
}

/// It goes on answering, so it is not hung, and requests do not wait for each other.
#[test]
fn the_browser_ends_requests_that_the_network_process_never_answers() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Silent));
    let limit = HANG + Duration::from_secs(1);
    browser.network.end_requests_after(limit);
    let since = Instant::now();
    let asked = browser.ask("a.example", "/");
    let begun = browser.ask("a.example", BEGUN);
    let mut events = Vec::new();
    while events.len() < 3 {
        assert!(since.elapsed() < WAIT, "still waiting: {events:?}");
        events.extend(browser.pump());
    }
    assert!(since.elapsed() >= limit, "{:?}", since.elapsed());
    let [Event::Answered(first, Ok(_)), rest @ ..] = &events[..] else {
        panic!("{events:?}")
    };
    assert_eq!(*first, begun);
    let silent = [
        Event::Answered(asked, Err(Failure::NoAnswer)),
        Event::Arrived(begun, Err(Failure::FellSilent)),
    ];
    assert!(silent.iter().all(|event| rest.contains(event)), "{rest:?}");
    // The process runs on, and nothing more is heard of them.
    browser.look_for(Duration::from_secs(2));
    assert!(browser.network.is_running());
}

/// Or the browser would end requests to servers that still have time.
#[test]
fn the_browser_waits_longer_than_the_network_process() {
    let patience = fetching::Patience::default();
    let margin = Duration::from_secs(10);
    assert!(LONGEST_SILENCE >= patience.answer.max(patience.silence) + margin);
}

#[test]
fn time_in_which_the_browser_does_not_look_is_not_held_against_it() {
    let mut browser = Browser::new(launcher());
    let asked = browser.ask("127.0.0.1", "/");
    assert_eq!(browser.failure(asked), Failure::NotPublic);
    // It is asked, and answers, while the browser is busy with something else for longer
    // than a hang takes.
    browser.look_for(Duration::from_millis(1100));
    std::thread::sleep(HANG + Duration::from_secs(1));
    assert_eq!(browser.network.pump(), []);
    // The computer sleeps: neither runs, and then both do again.
    browser.network.suspend_for_tests(true).unwrap();
    browser.look_for(Duration::from_millis(1100));
    std::thread::sleep(HANG + Duration::from_secs(1));
    assert_eq!(browser.network.pump(), []);
    browser.network.suspend_for_tests(false).unwrap();
    browser.look_for(Duration::from_secs(1));
    assert!(browser.network.is_running());
}

fn much_memory() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn past_256_mib_it_is_ended_whichever_memory_it_is() {
    let _turn = much_memory();
    for how in [Misbehaviour::GrowMemory, Misbehaviour::GrowSharedMemory] {
        assert_eq!(stopped_by(how), Stop::OverMemory, "{how:?}");
    }
}

#[test]
fn just_below_256_mib_it_stays_and_just_above_it_is_ended() {
    let _turn = much_memory();
    for kind in ["own", "share"] {
        let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
        assert_eq!(browser.try_to("share 100"), 0);
        let used = browser.network.memory_for_tests().unwrap();
        let room = (Program::Network.memory_limit() - used) / MIB;
        assert_eq!(browser.try_to(&format!("{kind} {}", room - 8)), 0);
        browser.look_for(Duration::from_millis(300));
        assert!(browser.network.is_running(), "{kind}: ended below");
        browser.ask("a.example", &format!("{kind} 16"));
        let events = browser.until_ended();
        assert_eq!(events.last(), Some(&Event::Ended(Stop::OverMemory)));
    }
}

/// What Windows Sockets say when the lockdown refuses a connection.
const REFUSED: u32 = 10013;

/// This computer's address on the network through which it reaches others. Nothing is
/// sent: only the way there is looked up.
fn own_address() -> Ipv4Addr {
    let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
    socket.connect("192.0.2.1:9").unwrap();
    match socket.local_addr().unwrap().ip() {
        IpAddr::V4(address) => address,
        IpAddr::V6(address) => panic!("{address}"),
    }
}

/// Whether Windows takes the network with this address for one at home or at work.
fn is_private_network(address: Ipv4Addr) -> bool {
    let question = format!(
        "(Get-NetIPAddress -IPAddress {address} | Get-NetConnectionProfile).NetworkCategory"
    );
    let powershell = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &question])
        .output()
        .unwrap();
    let category = String::from_utf8_lossy(&powershell.stdout)
        .trim()
        .to_owned();
    println!("the network of {address}: {category}");
    ["Private", "DomainAuthenticated"].contains(&&*category)
}

#[test]
fn it_reaches_nothing_on_this_computer() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let v4 = TcpListener::bind("127.0.0.1:0").unwrap();
    let v6 = TcpListener::bind("[::1]:0").unwrap();
    // Windows itself listens on this port, at every address of the computer.
    let own = SocketAddr::from((own_address(), 135));
    for address in [v4.local_addr().unwrap(), v6.local_addr().unwrap(), own] {
        let order = format!("connect {address}");
        assert_eq!(attack::attack(&order), Some(0), "{order}: nobody could");
        let error = browser.try_to(&order);
        println!("{order}: {error}");
        assert_ne!(error, 0, "{order}");
    }
}

/// Windows refuses only the networks that this computer is part of and that it calls
/// private. `SECURITY.md` says what that leaves open.
#[test]
fn it_does_not_reach_the_network_at_home() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    // Refused for where it leads, and not because nothing connects at all.
    assert_ne!(browser.try_to("connect 192.0.2.1:80"), REFUSED);
    let own = own_address();
    let [a, b, c, d] = own.octets();
    // Whether anybody has it does not matter: Windows refuses it before it asks.
    let neighbour = Ipv4Addr::new(a, b, c, if d == 77 { 78 } else { 77 });
    let error = browser.try_to(&format!("connect {neighbour}:80"));
    println!("a neighbour of {own}: {error}");
    if is_private_network(own) {
        assert_eq!(error, REFUSED);
    } else {
        println!("NOT CHECKED: Windows does not call this computer's network private");
    }
}

/// It refuses their neighbours, so it has to know them in there too.
#[test]
fn it_learns_all_of_this_computers_own_addresses() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let own = ("..localmachine", 0).to_socket_addrs().unwrap();
    let count = own.filter(|own| !own.ip().is_loopback()).count();
    println!("{count} addresses");
    assert_ne!(count, 0);
    assert_eq!(browser.try_to(&format!("own-addresses {count}")), 0);
    assert_ne!(browser.try_to(&format!("own-addresses {}", count + 1)), 0);
}

#[test]
fn it_makes_no_windows_starts_no_programs_and_opens_none_of_the_persons_files() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let profile = std::env::var("USERPROFILE").unwrap();
    let file = Path::new(&profile).join(format!("rust-browser-test-{}", std::process::id()));
    std::fs::write(&file, "x").unwrap();
    let system = std::env::var("SystemRoot").unwrap();
    // Its library does not load; no child processes, for which Windows Server 2025 has no
    // code of its own; access denied.
    let results = [
        ("window x".to_owned(), &[1114][..]),
        (
            format!("start {system}\\System32\\where.exe"),
            &[367, u32::MAX],
        ),
        (format!("read {}", file.display()), &[5]),
        (format!("write {}", file.display()), &[5]),
    ]
    .map(|(order, expected)| {
        let free = attack::attack(&order);
        (free, browser.try_to(&order), expected, order)
    });
    std::fs::remove_file(&file).unwrap();
    for (free, error, expected, order) in results {
        assert_eq!(free, Some(0), "{order}: nobody could");
        println!("{order}: {error}");
        assert!(expected.contains(&error), "{order}: {error}");
    }
}

/// They would have `rustls-platform-verifier` trust whoever they name.
#[test]
fn no_environment_variable_names_other_certificates() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    for name in ["SSL_CERT_FILE", "SSL_CERT_DIR", "HTTPS_PROXY", "PATH"] {
        assert_ne!(browser.try_to(&format!("variable {name}")), 0, "{name}");
    }
    assert_eq!(browser.try_to("variable SystemRoot"), 0);
}

#[test]
fn the_network_program_with_test_only_modes_says_so_to_the_packaging() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_rust-browser-network")).unwrap();
    let text = TEST_ONLY_MODES.as_bytes();
    assert!(program.windows(text.len()).any(|bytes| bytes == text));
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/windows/package.ps1");
    let package = std::fs::read_to_string(package).unwrap();
    assert!(package.contains(TEST_ONLY_MODES));
}

#[test]
fn a_stopped_request_is_not_heard_of_again() {
    let mut browser = Browser::new(launcher());
    let stopped = browser.ask("nothing.invalid", "/");
    browser.network.stop(stopped);
    let other = browser.ask("127.0.0.1", "/");
    let deadline = Instant::now() + WAIT;
    let mut heard = Vec::new();
    while heard.is_empty() && Instant::now() < deadline {
        heard = browser.pump();
    }
    browser.look_for(Duration::from_secs(1));
    let refused = Event::Answered(other, Err(Failure::NotPublic));
    assert_eq!(heard, [refused]);
}

/// Nor could a build for people: only the misbehaving mode's reads that command line at all.
#[cfg(not(feature = "test-server"))]
#[test]
fn without_the_way_to_the_test_server_it_ends_when_told_of_one() {
    let mut launcher = launcher();
    launcher.use_test_server(page_bridge::windows::TestServer {
        tunnel: "none".to_owned(),
        issuer: vec![1, 2],
    });
    let mut browser = Browser::new(launcher);
    browser.ask("page.example", "/");
    let events = browser.until_ended();
    let [
        Event::Answered(_, Err(Failure::ProcessEnded)),
        Event::Ended(Stop::Crashed { code: Some(2) }),
    ] = &events[..]
    else {
        panic!("{events:?}")
    };
}
