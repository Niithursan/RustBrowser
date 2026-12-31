//! Stop on pages whose page process answers but never says that they can be shown, or that
//! they are complete. Needs the page program with its test-only modes
//! (`cargo build -p rust-browser-page --features misbehave`), beside the network program that
//! the other tests of `own_sites.rs` need.
use super::*;
use page_bridge::{
    host::{AFTER_STOP, TICK},
    windows::Program,
};

const NEVER_READY: &str = "https://page.example/never-ready";
const OTHER_NEVER_READY: &str = "https://other.example/never-ready";
const NEVER_COMPLETE: &str = "https://page.example/never-complete";

/// Presses Stop once the page has loaded for a moment, and then sees that it is not given up
/// at once.
fn stop(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    if p.at.elapsed() < Duration::from_secs(1) {
        return Ok(());
    }
    p.command(el, 0, Command::Stop)?;
    let (loading, hung) = own(p.s()?, |own| (own.loading(), own.hung()))?;
    expect("Stop ended it at once, or it hangs", loading && !hung)?;
    // Of what the toolbar says from here on, which each step below waits for.
    ask_toolbar(p, TAB)?;
    p.next();
    Ok(())
}

/// Whether the tab stopped loading, which must not be early. That it does at all is up to the
/// limit for each phase.
fn is_over(p: &mut Probe) -> Result<bool, String> {
    let (loading, hung) = own(p.s()?, |own| (own.loading(), own.hung()))?;
    let took = p.at.elapsed();
    expect("It hangs", !hung)?;
    expect(
        "It was given up early",
        loading || took >= AFTER_STOP - 2 * TICK,
    )?;
    Ok(!loading)
}

/// The marks: the tall page's process, and that of the page that never shows.
fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| p.command(el, 0, Command::Navigate(to.into()));
    let phase = p.phase;
    match phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            own_engine.misbehave_only(Program::Page, "stall");
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.marks = vec![0; 2];
            p.next();
        }
        1 if start_page_shown(p.s()?).is_some() => {
            go(p, TALL)?;
            p.next();
        }
        // On another site, so in a page process of its own.
        2 if shown(p.s()?).is_some_and(|page| page.1 == "Tall") => {
            p.marks[0] = processes(p.s()?)?[0];
            go(p, OTHER_NEVER_READY)?;
            p.next();
        }
        3 | 7 => {
            let address = if p.phase == 3 {
                OTHER_NEVER_READY
            } else {
                NEVER_READY
            };
            if stays(p.s()?, address)? {
                p.marks[1] = processes(p.s()?)?[0];
                stop(p, el)?;
            }
        }
        4 | 8 => {
            if is_over(p)? {
                let tall = p.marks[0];
                expect("It did not go back", is_back(p.s()?, tall)?)?;
                p.next();
            }
        }
        5 if toolbar_shows(p, false, TALL)? && !runs(p.marks[1]) => p.next(),
        // On the same site, so in the tall page's.
        6 => {
            go(p, NEVER_READY)?;
            p.next();
        }
        9 if toolbar_shows(p, false, TALL)? => {
            expect("The tall page's process ended", runs(p.marks[0]))?;
            // Without a page before: the new tab had not shown its first page yet.
            p.command(el, 0, Command::NewOwnEngineTab)?;
            go(p, NEVER_READY)?;
            ask_toolbar(p, TAB)?;
            p.next();
        }
        10 => {
            let s = p.s()?;
            let process = processes(s)?[0];
            let is_there = own(s, |own| own.address() == NEVER_READY && own.has_page())?;
            if is_there && process != 0 && toolbar_shows(p, true, NEVER_READY)? {
                expect(
                    "There is a page before",
                    !own(p.s()?, |own| own.shows_before())?,
                )?;
                p.marks[1] = process;
                stop(p, el)?;
            }
        }
        11 if is_over(p)? => {
            let (has_page, stopped) = own(p.s()?, |own| (own.has_page(), own.stopped()))?;
            expect(
                "It has a page, or a stopped one",
                !has_page && stopped.is_none(),
            )?;
            p.next();
        }
        12 if toolbar_shows(p, false, NEVER_READY)? && !runs(p.marks[1]) => {
            go(p, NEVER_COMPLETE)?;
            p.next();
        }
        // What shows stays.
        13 if own(p.s()?, |own| own.area().shown_pixel(4, 4))? == Some(BLUE) => stop(p, el)?,
        14 if is_over(p)? => {
            let page = shown(p.s()?).map(|page| (page.0, page.1, page.2));
            expect("It is gone", page == Some((NEVER_COMPLETE, "Never", BLUE)))?;
            expect("Its process ended", processes(p.s()?)?[0] != 0)?;
            p.next();
        }
        15 if toolbar_shows(p, false, NEVER_COMPLETE)? => {
            p.log.push("own engine: Stop on pages that stall".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let marks = p.marks.clone();
        let runs = p.marks.get(1).is_some_and(|&id| runs(id));
        let toolbar = (toolbar_answer(p), runs);
        let s = p.s()?;
        let state = own(s, |own| (own.process_ids(), own.loading(), own.address()))?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, {state:?}, marks {marks:?}, {toolbar:?}",
            shown(s)
        ));
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program with test-only modes and the network program with test-server"]
fn native_own_engine_stop_ends_a_page_that_never_shows() {
    SITE.get_or_init(start_site);
    hold_back(false);
    let (root, _) = run("own-engine-stalls", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
