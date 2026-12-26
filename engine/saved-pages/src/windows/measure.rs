//! What the system engine needs for a saved page: memory (issues #181 and #188) and time
//! (issue #195).

use super::browser::{Browser, LOADING, Result, Use, now};
use super::memory::engine_memory;
use super::parts;
use super::record::{answer_from, engine_version, settle};
use crate::folder::Folder;
use crate::recording::{Measures, Memory, MemoryRun, Steps, Times, View, middle};
use crate::trace::Span;
use std::time::{Duration, Instant};

const EMPTY: &str = "about:blank";
/// Memory counts once it has been steady for this long, but not before `LEAST`.
const STEADY: usize = 10;
const LEAST: Duration = Duration::from_secs(15);
const MOST: Duration = Duration::from_secs(75);

const MEMORY_RUNS: usize = 3;
/// Two give the same as one alone; with four, Wikipedia's front page read 8% more.
const MEMORY_AT_ONCE: usize = 2;
/// How often a page is opened for its times; the first does not count.
const OPENINGS: usize = 6;
const STEPS: u32 = 100;
/// How often the steps are taken until each has its picture.
const TRIES: usize = 4;
/// The same steps as the own engine's (`engine/tests/measure.rs`).
const ZOOMS: [f64; 18] = [
    1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0, 4.0, 3.0, 2.5, 2.0, 1.75, 1.5, 1.25, 1.1,
];

/// Reads the memory once a second until it no longer changes.
fn settled(browser: &mut Browser) -> Result<f64> {
    let start = Instant::now();
    let mut read = Vec::new();
    loop {
        browser.wait(Duration::from_secs(1));
        read.push(engine_memory()?);
        let last = &read[read.len().saturating_sub(STEADY)..];
        let most = last.iter().copied().fold(f64::MIN, f64::max);
        let least = last.iter().copied().fold(f64::MAX, f64::min);
        let steady = last.len() == STEADY && most - least <= (most * 0.01).max(3.0);
        if (steady && start.elapsed() >= LEAST) || start.elapsed() >= MOST {
            return Ok(middle(last.iter().copied()));
        }
    }
}

/// One reading of the memory, in a process that has done nothing else.
pub fn memory_run(folder: &Folder, zoom: u32) -> Result<MemoryRun> {
    let address = folder.page()?.address;
    let mut browser = Browser::open(Use::Program)?;
    let unknown = answer_from(&browser, folder)?;
    browser.set_view(View { zoom, ..View::WIDE })?;
    browser.load(EMPTY, LOADING)?;
    let empty = settled(&mut browser)?;
    let mut most = empty;
    browser.go(&address)?;
    // Until it has loaded, and then a little longer for the pictures to be drawn.
    let start = Instant::now();
    let mut loaded = None;
    while loaded.is_none_or(|at: Instant| at.elapsed() < Duration::from_secs(1)) {
        browser.wait(Duration::from_millis(100));
        most = most.max(engine_memory()?);
        match browser.take_loaded() {
            Some(true) => loaded = Some(Instant::now()),
            Some(false) => return Err(format!("{address} did not load")),
            None if loaded.is_none() && start.elapsed() > LOADING => {
                return Err(format!("{address} did not load in time"));
            }
            None => {}
        }
    }
    let settled = settled(&mut browser)?;
    // From start to end in at most 100 steps, as a person looks through a page.
    for step in 1..=100 {
        let script = format!(
            "(() => {{ const long = document.documentElement.scrollHeight - innerHeight; \
             const step = Math.max(innerHeight, long / 100); \
             scrollTo({{top: step * {step}, behavior: 'instant'}}); \
             return step * {step} >= long; }})()"
        );
        let at_the_end = browser.ask(&script)? == "true";
        browser.wait(Duration::from_millis(100));
        most = most.max(engine_memory()?);
        if at_the_end {
            break;
        }
    }
    unknown.none().map_err(|e| format!("{address}: {e}"))?;
    let most = most.max(settled);
    Ok(MemoryRun {
        empty,
        settled,
        most,
    })
}

/// How long the system engine takes to open the page, and for each step of resizing and
/// zooming it. Nothing else should run on the computer meanwhile.
pub fn times(folder: &Folder) -> Result<Times> {
    let address = folder.page()?.address;
    let mut browser = Browser::open(Use::Program)?;
    let unknown = answer_from(&browser, folder)?;
    browser.set_view(View::WIDE)?;
    let (first_show, complete) = openings(&mut browser, &address)?;
    // From where a person has read some of the page.
    browser.ask("scrollTo({top: 3 * innerHeight, behavior: 'instant'})")?;
    let resize = steps(&mut browser, Duration::from_millis(150), |browser, step| {
        browser.set_size(View::WIDE.width - 8 * step, View::WIDE.height)
    });
    let zoom = steps(&mut browser, Duration::from_millis(400), |browser, step| {
        browser.set_zoom(ZOOMS[step as usize % ZOOMS.len()])
    });
    unknown.none().map_err(|e| format!("{address}: {e}"))?;
    Ok(Times {
        first_show,
        complete,
        resize: resize.map_err(|e| format!("{address}, resizing: {e}"))?,
        zoom: zoom.map_err(|e| format!("{address}, zooming: {e}"))?,
    })
}

/// The first picture and the complete page, in the middle of several openings.
fn openings(browser: &mut Browser, address: &str) -> Result<(f64, f64)> {
    browser.start_trace()?;
    let mut spans = Vec::new();
    for _ in 0..OPENINGS {
        browser.load(EMPTY, LOADING)?;
        browser.wait(Duration::from_millis(300));
        let start = now();
        browser.load(address, LOADING)?;
        settle(browser, address)?;
        browser.wait(Duration::from_millis(500));
        spans.push((start, now()));
    }
    let events = browser.end_trace()?;
    let opened = |find: fn(&Span) -> Option<f64>| {
        let times = spans.iter().skip(1).map(|&(from, to)| {
            let shown = find(&Span::new(&events, from, to))?;
            Some((shown - from) / 1000.0)
        });
        let times: Option<Vec<f64>> = times.collect();
        let times = times.ok_or_else(|| format!("{address}: a picture is not in the trace"))?;
        Ok::<_, String>(tenths(middle(times)))
    };
    let first_show = opened(|span| span.first_show())?;
    Ok((first_show, opened(|span| span.complete())?))
}

/// Takes the steps with this long between two. If one was still being drawn when the next
/// began, all are taken again with more time: leaving it out would hide the slowest.
fn steps(
    browser: &mut Browser,
    mut gap: Duration,
    step: impl Fn(&Browser, u32) -> Result<()>,
) -> Result<Steps> {
    for _ in 0..TRIES {
        browser.set_view(View::WIDE)?;
        browser.wait(Duration::from_millis(500).max(gap));
        browser.start_trace()?;
        let mut starts = Vec::new();
        for number in 1..=STEPS {
            starts.push(now());
            step(browser, number)?;
            browser.wait(gap);
        }
        starts.push(now());
        let events = browser.end_trace()?;
        let times = starts.windows(2).map(|pair| {
            let shown = Span::new(&events, pair[0], pair[1]).last_show()?;
            Some((shown - pair[0]) / 1000.0)
        });
        if let Some(times) = times.collect::<Option<Vec<f64>>>() {
            let Steps { count, half, most } = Steps::of(times);
            let (half, most) = (tenths(half), tenths(most));
            return Ok(Steps { count, half, most });
        }
        gap *= 2;
    }
    Err("a step has no picture in the trace".to_owned())
}

fn tenths(number: f64) -> f64 {
    (number * 10.0).round() / 10.0
}

/// Measures each of these pages, and calls `then` with what was found. The memory of all is
/// read first, each time in a process of its own, and the times one after the other when
/// that is done. A page that fails does not keep the others from being measured.
pub fn measure(
    pages: &[Folder],
    day: &str,
    mut then: impl FnMut(usize, Result<Measures>) -> Result<()>,
) -> Result<()> {
    let zooms = [View::WIDE.zoom, View::ZOOMED.zoom];
    let mut jobs = Vec::new();
    // All pages once, then all of them again, so that whatever else happens on the
    // computer meets different ones.
    for _ in 0..MEMORY_RUNS {
        for page in 0..pages.len() {
            jobs.extend(zooms.map(|zoom| (page, zoom)));
        }
    }
    let read: Vec<Result<MemoryRun>> = parts::each(&jobs, MEMORY_AT_ONCE, |&(page, zoom)| {
        parts::start("memory-run", &pages[page], &[zoom.to_string()])
    });
    let engine = engine_version()?;
    for (page, folder) in pages.iter().enumerate() {
        let memory = zooms.iter().map(|&zoom| {
            let all = jobs.iter().zip(&read);
            let of_it = all.filter(|(job, _)| **job == (page, zoom));
            let runs: Result<Vec<MemoryRun>> = of_it.map(|(_, run)| run.clone()).collect();
            Ok(Memory::of(zoom, runs?))
        });
        let measures = memory.collect::<Result<Vec<Memory>>>().and_then(|memory| {
            Ok(Measures {
                engine: engine.clone(),
                measured: day.to_owned(),
                memory,
                times: parts::answer(parts::start("times", folder, &[])?)?,
            })
        });
        then(page, measures)?;
    }
    Ok(())
}
