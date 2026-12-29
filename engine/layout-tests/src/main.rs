//! Runs web-platform-tests' picture and crash tests, and its size and position
//! checks, against the own engine.
//!
//! How to use it: engine/tests/wpt-layout/README.md.

mod checkout;
mod checks;
mod compare;
mod discover;
mod features;
mod markup;
mod pool;
mod report;
mod worker;
mod xhtml;

use checkout::Checkout;
use discover::{Kind, Test};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};
use worker::{Answer, Outcome, Request};

/// How long one test may take, its page and its references together; longer is
/// a hang. Change it only with a written reason.
pub const LIMIT: Duration = Duration::from_secs(10);

/// How many lost tests get pictures without being asked for, for the files a CI
/// run uploads.
const LOST_PICTURES: usize = 40;

const USAGE: &str = "\
Runs web-platform-tests' picture and crash tests, and its size and position checks,
against the own engine.

    cargo run --release -p own-engine-layout-tests -- [OPTIONS] [PATH...]

A PATH keeps only the tests with that text in their name, such as css/CSS2/floats.

    --fetch            first fetch the tests at the pinned commit into the build folder
    --full             also draw every other page that runs no script, for crashes and hangs
    --pictures         write the pictures of every failing test
    --update-list      add newly passing tests to the must-pass list
    --jobs N           how many tests run at once (by default, one for each processor)
    --checkout FOLDER  use the tests in FOLDER, whatever commit they are from
    --list FILE        use another must-pass list
    --out FOLDER       where results.tsv and the pictures go";

struct Options {
    fetch: bool,
    full: bool,
    pictures: bool,
    update_list: bool,
    jobs: usize,
    checkout: Option<PathBuf>,
    list: PathBuf,
    out: PathBuf,
    paths: Vec<String>,
}

fn engine_dir() -> &'static Path {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.parent().unwrap_or(here)
}

fn build_dir() -> PathBuf {
    let engine = engine_dir();
    engine.parent().unwrap_or(engine).join("target")
}

impl Options {
    /// Reads the command line; `None` when it asks for help.
    fn read(arguments: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
        let processors = std::thread::available_parallelism().map_or(2, usize::from);
        let mut options = Options {
            fetch: false,
            full: false,
            pictures: false,
            update_list: false,
            jobs: processors,
            checkout: None,
            list: engine_dir().join("tests/wpt-layout/must-pass.txt"),
            out: build_dir().join("layout-tests"),
            paths: Vec::new(),
        };
        let mut arguments = arguments;
        while let Some(argument) = arguments.next() {
            let mut value = || {
                let value = arguments.next();
                value.ok_or_else(|| format!("{argument} needs a value"))
            };
            match argument.as_str() {
                "--help" | "-h" => return Ok(None),
                "--fetch" => options.fetch = true,
                "--full" => options.full = true,
                "--pictures" => options.pictures = true,
                "--update-list" => options.update_list = true,
                "--jobs" => {
                    let jobs = value()?.parse().ok().filter(|&jobs| jobs > 0);
                    options.jobs = jobs.ok_or("--jobs needs a number above 0")?;
                }
                "--checkout" => options.checkout = Some(value()?.into()),
                "--list" => options.list = value()?.into(),
                "--out" => options.out = value()?.into(),
                other if other.starts_with('-') => return Err(format!("unknown option {other}")),
                path => options.paths.push(path.replace('\\', "/")),
            }
        }
        Ok(Some(options))
    }

    fn wants(&self, name: &str) -> bool {
        self.paths.is_empty() || self.paths.iter().any(|path| name.contains(path.as_str()))
    }
}

/// Prints a line. Whoever reads them may stop early, as `head` does.
macro_rules! say {
    ($($text:tt)*) => {
        let _ = writeln!(std::io::stdout(), $($text)*);
    };
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let done = match arguments.as_slice() {
        [first, checkout] if first == "--worker" => Checkout::at(Path::new(checkout))
            .and_then(|checkout| worker::serve(checkout, &engine_dir().join("fonts")))
            .map(|()| true),
        _ => match Options::read(arguments.into_iter()) {
            Ok(Some(options)) => run(&options),
            Ok(None) => {
                say!("{USAGE}");
                Ok(true)
            }
            Err(problem) => Err(format!("{problem}\n\n{USAGE}")),
        },
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::from(2)
        }
    }
}

/// Runs what was asked for. False when a listed test was lost or a page broke
/// the engine.
fn run(options: &Options) -> Result<bool, String> {
    let commit_file = engine_dir().join("tests/wpt-layout/commit.txt");
    let commit = read_file(&commit_file)?;
    let pinned = build_dir().join("wpt");
    let checkout = match &options.checkout {
        Some(folder) => Checkout::at(folder)?,
        None if options.fetch => Checkout::fetch(&pinned, commit.trim())?,
        None => Checkout::pinned(&pinned, commit.trim())?,
    };
    let listed = report::read_list(&read_file(&options.list)?)?;

    let start = Instant::now();
    let found = discover::tests(&checkout, options.jobs);
    let counts = |kind| {
        let all = found.tests.iter().filter(|t| t.kind == kind);
        let (count, supported) = all.fold((0, 0), |(count, supported), test| {
            (count + 1, supported + usize::from(test.counts()))
        });
        (count, supported)
    };
    let (free, counted) = counts(Kind::Layout);
    let columns = found.tests.iter();
    let columns = columns.filter(|t| t.kind == Kind::Layout && t.is_of_columns());
    let columns = columns.count();
    let supported = counted - columns;
    let first = found.tests.iter();
    let first = first.filter(|t| t.kind == Kind::Layout && t.in_milestone_1);
    let (checks, checked) = counts(Kind::Check);
    say!(
        "Found {} picture tests: {free} run no script. Milestone 2 supports all that \
         {supported} of them use, and milestone 1 all that {} use; {columns} more need only \
         columns beside that. Found {} crash tests: {} run \
         no script. Found {checks} size and position checks that need no script: {checked} are \
         in the chosen areas. ({:.1} s)",
        found.layout_tests,
        first.count(),
        found.crash_tests,
        counts(Kind::Crash).0,
        start.elapsed().as_secs_f32()
    );
    if found.tests.is_empty() {
        return Err("the checkout has no tests".to_owned());
    }

    let wanted = found.tests.iter().filter(|t| options.wants(&t.name));
    let (chosen, others): (Vec<&Test>, Vec<&Test>) =
        wanted.partition(|t| options.full || t.kind == Kind::Crash || t.counts());
    if !options.paths.is_empty() {
        say_why_not(&others);
    }
    if chosen.is_empty() {
        return Err("no test to run has that in its name".to_owned());
    }

    let start = Instant::now();
    let root = checkout.root().to_owned();
    let program = std::env::current_exe().map_err(|e| format!("this program's path: {e}"))?;
    let command = || {
        let mut command = Command::new(&program);
        command.arg("--worker").arg(&root);
        command
    };
    let requests: Vec<Request> = chosen.iter().map(|t| Request::new(t)).collect();
    let answers = pool::run(&command, &requests, options.jobs, LIMIT)?;
    let seconds = start.elapsed().as_secs_f32();

    let listed_here = listed.iter().filter(|name| options.wants(name));
    let report = report::Report::new(
        chosen.iter().copied().zip(&answers),
        &listed_here.cloned().collect(),
    );
    let text = report.text(options.full);
    say!("Ran {} tests in {seconds:.1} s.\n\n{text}", chosen.len());
    write_results(&options.out, &chosen, &answers)?;

    let lost: BTreeSet<&String> = report.lost.iter().map(|(name, _)| name).collect();
    let mut shown: Vec<(&Test, Request)> = chosen
        .iter()
        .zip(&requests)
        .zip(&answers)
        .filter(|((test, _), answer)| {
            // A page that broke the engine would only do it again.
            let drawn = matches!(answer.outcome, Outcome::Passed | Outcome::Drawn);
            let failed = !drawn && !answer.outcome.is_broken();
            failed && (options.pictures || lost.contains(&test.name))
        })
        .map(|((test, request), _)| (*test, request.clone()))
        .collect();
    if !options.pictures {
        shown.truncate(LOST_PICTURES);
    }
    write_pictures(options, &command, shown)?;

    if options.update_list && !report.new.is_empty() {
        let mut list = listed;
        let added = report.new.len();
        list.extend(report.new.iter().cloned());
        std::fs::write(&options.list, report::write_list(&list))
            .map_err(|e| format!("{}: {e}", options.list.display()))?;
        say!("Added {added} tests to {}.", options.list.display());
    }
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&summary);
        file.and_then(|mut file| writeln!(file, "{text}"))
            .map_err(|e| format!("the job summary: {e}"))?;
    }
    Ok(report.is_good())
}

fn read_file(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Names tests that were asked for but do not count, with what they need.
fn say_why_not(tests: &[&Test]) {
    const SHOWN: usize = 10;
    for test in tests.iter().take(SHOWN) {
        if test.kind == Kind::Check {
            say!("Not run: {} is outside the chosen areas", test.name);
            continue;
        }
        let needs: Vec<&str> = test.unsupported.iter().map(String::as_str).collect();
        say!("Not run: {} needs {}", test.name, needs.join(", "));
    }
    if tests.len() > SHOWN {
        say!("Not run: {} more like these", tests.len() - SHOWN);
    }
}

/// Writes one line for each test: its name, how it ended, what the engine
/// ignored on its page, and which share it counts in.
fn write_results(out: &Path, tests: &[&Test], answers: &[Answer]) -> Result<(), String> {
    let mut text = "test\tresult\tignored\tcounts in\n".to_owned();
    for (test, answer) in tests.iter().zip(answers) {
        let line = [
            test.name.clone(),
            report::says(&answer.outcome),
            answer.ignored.join(", "),
            test.counted_in().to_owned(),
        ];
        let line = line.map(|field| field.replace(['\t', '\n', '\r'], " "));
        text.push_str(&line.join("\t"));
        text.push('\n');
    }
    let file = out.join("results.tsv");
    std::fs::create_dir_all(out)
        .and_then(|()| std::fs::write(&file, text))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    say!("Every result is in {}.", file.display());
    Ok(())
}

/// Draws these tests again, this time keeping their pictures.
fn write_pictures(
    options: &Options,
    command: &(dyn Fn() -> Command + Sync),
    tests: Vec<(&Test, Request)>,
) -> Result<(), String> {
    let folder = options.out.join("pictures");
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    if tests.is_empty() {
        return Ok(());
    }
    let requests = tests.into_iter().map(|(test, request)| {
        let name = test.name.replace(
            |c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)),
            "_",
        );
        Request {
            pictures: Some(folder.join(name)),
            ..request
        }
    });
    let requests: Vec<Request> = requests.collect();
    pool::run(command, &requests, options.jobs, LIMIT)?;
    say!("Pictures of failing tests are in {}.", folder.display());
    Ok(())
}
