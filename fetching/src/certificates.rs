//! What a certificate names: its issuer's own certificate, and whether it was revoked.
//!
//! Windows asks for these while it checks a certificate, before the server is trusted,
//! so any server can have any address asked. Left to itself it asks every address,
//! private ones too, and the lockdown does not stop all of those. So the network program
//! has it ask here, where only public addresses are.

use crate::MOST_HEADERS;
use crate::cancel::Cancel;
use crate::connect::{self, Dial, Names};
use request_rules::{HTTP_PORT, named_by_certificate};
use std::io::Read;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use ureq::http::{self, StatusCode};
use ureq::unversioned::transport::Connector;

/// The longest that a check may wait for one of them. Windows itself wants 5 or 10
/// seconds.
const LONGEST: Duration = Duration::from_secs(15);
/// The most of one, in bytes. Windows itself would take 100 MiB for a list of revoked
/// certificates, and needs about four times a list's size to read it (measured), while the
/// network process is ended at 256 MiB. The lists of real issuers seen had at most 0.3 MiB.
const MOST: usize = 4 * 1024 * 1024;

/// Asks a public address for what a certificate names, without encryption and without
/// following a redirect. `None` if there is nothing within `wait`, or more than `most`.
pub fn certificate_file(address: &str, most: usize, wait: Duration) -> Option<Vec<u8>> {
    fetch(Dial::default(), Names::at(HTTP_PORT), address, most, wait)
}

pub fn fetch(
    dial: Dial,
    names: Names,
    address: &str,
    most: usize,
    wait: Duration,
) -> Option<Vec<u8>> {
    let (host, target) = named_by_certificate(address).ok()?;
    let (most, wait) = (most.min(MOST), wait.min(LONGEST));
    let config = ureq::config::Config::builder()
        .max_redirects(0)
        // By default it would take one from the environment.
        .proxy(None)
        .user_agent("")
        .accept("")
        .accept_encoding("")
        .max_response_header_size(MOST_HEADERS)
        .max_idle_connections(0)
        .timeout_global(Some(wait))
        .build();
    let agent = ureq::Agent::with_parts(config, ().chain(dial), names);
    let request = http::Request::get(format!("http://{host}{target}"));
    let request = request.body(()).ok()?;
    let deadline = Instant::now() + wait;
    let (found, file) = mpsc::sync_channel(1);
    // A thread of its own, because nothing can end a name lookup. Windows calls this on a
    // thread of its own too, so nothing here knows for which request the check is, or that
    // it was cancelled.
    thread::Builder::new()
        .name("certificate".to_owned())
        .spawn(move || {
            connect::asking(deadline, Cancel::default());
            // Whoever asked may have given up.
            let _ = found.send(read(&agent, request, most));
        })
        .ok()?;
    file.recv_timeout(wait).ok()?
}

fn read(agent: &ureq::Agent, request: http::Request<()>, most: usize) -> Option<Vec<u8>> {
    let answer = agent.run(request).ok()?;
    if answer.status() != StatusCode::OK {
        return None;
    }
    let mut file = Vec::new();
    // One more, to see that there is more.
    let mut contents = answer.into_body().into_reader().take(most as u64 + 1);
    contents.read_to_end(&mut file).ok()?;
    (file.len() <= most).then_some(file)
}
