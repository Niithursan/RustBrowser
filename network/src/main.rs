//! The network program. The browser starts it locked down, one for each running profile;
//! it is not meant to be run by hand. It opens no files and asks nothing of the local
//! network. It
//! must not link user32 or gdi32, which do not load with Win32k system calls disabled.
#![windows_subsystem = "windows"]

/// A network process that cannot get memory ends at once with its own exit code, so the
/// browser knows why.
#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: page_bridge::windows::Allocator = page_bridge::windows::Allocator;

fn main() {
    // One thread that panicked would leave its request without an end. Ended as a whole,
    // the browser notices.
    std::panic::set_hook(Box::new(|_| std::process::abort()));
    std::process::exit(run());
}

#[cfg(windows)]
fn run() -> i32 {
    use page_bridge::windows::Ends;

    let args: Vec<String> = std::env::args().collect();
    #[cfg_attr(not(feature = "misbehave"), expect(unused_mut))]
    let Some(mut ends) = Ends::from_args(&args) else {
        return 2;
    };
    // The lockdown's effect: this open must be refused. The browser checks the answer
    // before it asks for anything.
    let refused = ends.refused();
    // Windows asks for what certificates name, private addresses too, and the lockdown
    // does not stop all of those. Without this nothing is fetched at all.
    if page_bridge::windows::retrieve_for_certificates(fetching::certificate_file).is_err() {
        return 2;
    }
    #[cfg(feature = "misbehave")]
    if let Some(name) = ends.misbehaviour.take() {
        return misbehave::run(ends, refused, &name);
    }
    #[cfg(feature = "misbehave")]
    let test_server = ends.test_server.take();
    let Ends {
        mut from_browser,
        to_browser,
        process,
        ..
    } = ends;
    #[cfg_attr(not(feature = "test-server"), expect(unused_mut))]
    let mut new_fetcher: network_program::NewFetcher = Box::new(fetching::Fetcher::new);
    #[cfg(feature = "misbehave")]
    if let Some(server) = test_server {
        #[cfg(feature = "test-server")]
        match test_server::fetcher(server) {
            Ok(fetcher) => new_fetcher = fetcher,
            Err(_) => return 2,
        }
        #[cfg(not(feature = "test-server"))]
        {
            // This build has no way there.
            drop(server);
            return 2;
        }
    }
    network_program::serve(process, refused, &mut from_browser, to_browser, new_fetcher).code()
}

#[cfg(not(windows))]
fn run() -> i32 {
    // Network processes exist only on Windows so far; the loop is tested everywhere.
    2
}

/// The way to our own test server, in place of the internet. Test builds only.
#[cfg(all(windows, feature = "test-server"))]
mod test_server {
    use fetching::Fetcher;
    use network_program::NewFetcher;
    use page_bridge::windows::{TestServer, tunnel};
    use std::{io, net::SocketAddr};

    /// The one public address in the internet of a test.
    const SERVER: [u8; 4] = [93, 184, 215, 14];

    /// Every name under `.example` leads to the server, and no other name anywhere.
    pub fn fetcher(server: TestServer) -> io::Result<NewFetcher> {
        let here: SocketAddr = tunnel::enter(&server.tunnel)?;
        Ok(Box::new(move || {
            Fetcher::for_test_server(fetching::TestServer {
                look_up: Box::new(|name| {
                    let known = name.ends_with(".example").then(|| SERVER.into());
                    known.into_iter().collect()
                }),
                own_addresses: Vec::new(),
                connect_to: Box::new(move |_| Some(here)),
                issuer: server.issuer.clone(),
            })
        }))
    }
}

/// What the misbehaving mode does with Windows. Test builds only.
#[cfg(all(windows, feature = "misbehave"))]
mod misbehave {
    use network_program::misbehave::{Misbehaviour, TEST_ONLY_MODES, Then, check, serve};
    use page_bridge::windows::{Ends, Program, attack, grow_shared_memory};
    use request_rules::Request;
    use std::{hint::black_box, thread, time::Duration};

    pub fn run(mut ends: Ends, refused: u32, name: &str) -> i32 {
        // Keeps the text in the program.
        black_box(TEST_ONLY_MODES);
        let Some(how) = Misbehaviour::from_name(name) else {
            return 2;
        };
        let (input, output) = (&mut ends.from_browser, ends.to_browser);
        let rest = || loop {
            thread::sleep(Duration::from_secs(3600));
        };
        match serve(ends.process, refused, input, output, how, carry_out) {
            Then::Exit(exit) => exit.code(),
            Then::Do(Misbehaviour::Crash) => std::process::abort(),
            Then::Do(Misbehaviour::GrowMemory) => {
                // Each piece is filled in, so it is really used; the job refuses one past
                // the limit and the allocator ends the process.
                let mut kept: Vec<Vec<u8>> = Vec::new();
                loop {
                    kept.push(black_box(vec![1; 16 << 20]));
                }
            }
            Then::Do(Misbehaviour::GrowSharedMemory) => {
                let limit = Program::Network.memory_limit() as usize;
                grow_shared_memory(limit + (64 << 20));
                rest()
            }
            Then::Do(_) => rest(),
        }
    }

    fn carry_out(request: &Request) -> String {
        let order = &request.target;
        if order == "check" {
            return check(request);
        }
        match attack::attack(order) {
            Some(error) => format!("{order}: {error}"),
            None => format!("{order}: not an order"),
        }
    }
}
