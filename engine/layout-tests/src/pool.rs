//! Runs requests in worker processes, several at once. A worker that takes too
//! long is ended, and one that ended or was ended is replaced, so every request
//! gets an answer.

use crate::worker::{Answer, LINE, Outcome, Request};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

/// How long a worker may take to start: it reads the fonts.
const START: Duration = Duration::from_secs(60);

/// A worker process that is waiting for a request.
struct Worker {
    process: Child,
    requests: ChildStdin,
    answers: Receiver<String>,
}

impl Worker {
    fn start(command: &dyn Fn() -> Command) -> Result<Worker, String> {
        let problem = |e: std::io::Error| format!("starting a worker: {e}");
        let mut process = command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(problem)?;
        let (Some(requests), Some(output)) = (process.stdin.take(), process.stdout.take()) else {
            return Err("a worker has no pipes".to_owned());
        };
        let (send, answers) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                // Anything else the process prints is not for us.
                if let Some(at) = line.find(LINE)
                    && send.send(line[at + LINE.len()..].to_owned()).is_err()
                {
                    break;
                }
            }
        });
        let mut worker = Worker {
            process,
            requests,
            answers,
        };
        match worker.answers.recv_timeout(START) {
            Ok(line) if line == "ready" => Ok(worker),
            other => Err(format!(
                "a worker did not start: {other:?}, {}",
                worker.end()
            )),
        }
    }

    /// The answer to a request, and whether the worker can take another.
    fn ask(&mut self, request: &Request, limit: Duration) -> Result<(Answer, bool), String> {
        let broken = |outcome| Answer {
            outcome,
            ignored: Vec::new(),
        };
        let line = serde_json::to_string(request).map_err(|e| format!("a request: {e}"))?;
        // A worker that is gone is noticed below.
        let _ = writeln!(self.requests, "{line}").and_then(|()| self.requests.flush());
        match self.answers.recv_timeout(limit) {
            Ok(line) => {
                let answer: Answer =
                    serde_json::from_str(&line).map_err(|e| format!("an answer: {e}"))?;
                Ok((answer, true))
            }
            Err(RecvTimeoutError::Timeout) => {
                self.end();
                Ok((broken(Outcome::Hung), false))
            }
            Err(RecvTimeoutError::Disconnected) => {
                let how = format!("its process ended: {}", self.end());
                Ok((broken(Outcome::Crashed(how)), false))
            }
        }
    }

    /// Ends the process if it still runs, and says how it ended.
    fn end(&mut self) -> String {
        if let Ok(Some(status)) = self.wait_a_moment() {
            return status.to_string();
        }
        let _ = self.process.kill();
        match self.process.wait() {
            Ok(status) => status.to_string(),
            Err(e) => e.to_string(),
        }
    }

    /// A process whose output just ended is about to end itself.
    fn wait_a_moment(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        for _ in 0..20 {
            if let Some(status) = self.process.try_wait()? {
                return Ok(Some(status));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(None)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Answers every request, in their order, with `jobs` workers at once. Each may
/// take `limit`.
pub fn run(
    command: &(dyn Fn() -> Command + Sync),
    requests: &[Request],
    jobs: usize,
    limit: Duration,
) -> Result<Vec<Answer>, String> {
    let next = AtomicUsize::new(0);
    let work = || -> Result<Vec<(usize, Answer)>, String> {
        let mut answers = Vec::new();
        let mut worker: Option<Worker> = None;
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(request) = requests.get(at) else {
                return Ok(answers);
            };
            let mut running = match worker.take() {
                Some(worker) => worker,
                None => Worker::start(command)?,
            };
            let (answer, usable) = running.ask(request, limit)?;
            answers.push((at, answer));
            worker = usable.then_some(running);
        }
    };
    let mut answers = Vec::with_capacity(requests.len());
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..jobs.min(requests.len()).max(1))
            .map(|_| scope.spawn(work))
            .collect();
        for thread in threads {
            let part = thread
                .join()
                .map_err(|_| "a thread panicked".to_owned())??;
            answers.extend(part);
        }
        Ok::<(), String>(())
    })?;
    answers.sort_unstable_by_key(|(at, _)| *at);
    Ok(answers.into_iter().map(|(_, answer)| answer).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs this test program again as a worker that misbehaves as the request's
    /// path says.
    fn stand_in() -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "pool::tests::a_stand_in_worker", "--ignored"]);
        command.arg("--nocapture");
        command
    }

    #[test]
    #[ignore = "a worker process for the other tests"]
    fn a_stand_in_worker() {
        println!("{LINE}ready");
        for line in std::io::stdin().lock().lines() {
            let request: Request = serde_json::from_str(&line.unwrap()).unwrap();
            match request.path.as_str() {
                "ends" => std::process::exit(7),
                "hangs" => std::thread::sleep(Duration::from_secs(600)),
                _ => println!("{LINE}{{\"outcome\":\"Passed\",\"ignored\":[]}}"),
            }
        }
    }

    #[test]
    fn a_page_that_hangs_or_ends_its_process_costs_only_itself() {
        let requests = ["a", "ends", "b", "hangs", "c", "d"].map(|path| Request {
            path: path.into(),
            references: Vec::new(),
            compare: false,
            measure: None,
            pictures: None,
        });
        let answers = run(&stand_in, &requests, 2, Duration::from_secs(2)).unwrap();
        let outcomes: Vec<Outcome> = answers.into_iter().map(|a| a.outcome).collect();
        assert!(
            matches!(&outcomes[1], Outcome::Crashed(how) if how.contains('7')),
            "{outcomes:?}"
        );
        assert_eq!(outcomes[3], Outcome::Hung);
        for at in [0, 2, 4, 5] {
            assert_eq!(outcomes[at], Outcome::Passed);
        }
    }
}
