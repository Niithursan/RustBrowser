//! Links to a part of the same own-engine page: the page goes there without being loaded again,
//! each is a step in the tab's list, and Back returns to where the page was left.
//!
//! Needs the page program (`cargo build -p rust-browser-page`). CI machines run it with
//! `PAGE_LOCKDOWN=appcontainer`.
use super::own_marking::send;
use super::*;
use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP};

const SECTIONS: &str = "rust-browser:test/sections";
/// How wide the contents of the page are; they are in the middle of the page area.
const WIDTH: f64 = 720.0;

/// Links of the page and where Edge has their middle, from the left edge of the contents and
/// from the top of the page.
const MOON: (f64, f64) = (119.0, 204.0);
const CAFE: (f64, f64) = (177.0, 228.0);
const NOWHERE: (f64, f64) = (219.0, 306.0);
const FOOTNOTE: (f64, f64) = (290.0, 638.0);

/// Clicks a link of the page shown.
fn click(s: &Session, (x, y): (f64, f64)) -> Result<(), String> {
    let (own, scroll, _) = own_page_rows(s).ok_or("No page to click")?;
    let scale = s.window.scale_factor();
    let bar = f64::from(crate::page_area::scrollbar(scale));
    let room = (f64::from(own.area().shown_size().0) - bar) / scale;
    let at = ((room - WIDTH).max(0.0) / 2.0 + x, y - f64::from(scroll));
    send(own, scale, WM_LBUTTONDOWN, 1, at);
    send(own, scale, WM_LBUTTONUP, 0, at);
    Ok(())
}

/// What is done at each step below. Before that the page has to be at a part, as far down as in
/// Edge; only for the old anchor `moon` Edge stops 18 pixels above its heading.
enum Next {
    Click((f64, f64)),
    Do(Command),
    End,
}

/// Marks: the page process, then the rows of the picture at the top.
fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use Next::{Click, Do, End};
    let phase = p.phase as usize;
    if phase == 0 {
        p.command(el, 0, Command::SetOwnEngine(true))?;
        p.command(el, 0, Command::NewOwnEngineTab)?;
        p.next();
        return Ok(());
    }
    if p.at.elapsed() > STALLED {
        let s = p.s()?;
        let tab = s.tabs.active().ok_or("No tab")?;
        let own = tab.content.engine.own().ok_or("No own-engine tab")?;
        let (list, at) = (own.list_for_tests(), own.scroll());
        return Err(format!(
            "Phase {phase} did not finish at {} {at}: {list:?}, {:?}",
            tab.url, tab.content.state.message
        ));
    }
    if phase == 1 {
        if own_page_rows(p.s()?).is_some() {
            p.command(el, 0, Command::Navigate(SECTIONS.into()))?;
            p.next();
        }
        return Ok(());
    }
    let cafe = "#caf%C3%A9%20%E6%BD%AE";
    let (part, y, next) = match phase {
        2 => ("", 0.0, Click(MOON)),
        3 => ("#moon", 593.0, Click(FOOTNOTE)),
        4 => ("#note-2", 1139.0, Do(Command::Back)),
        5 => ("#moon", 593.0, Do(Command::Back)),
        6 => ("", 0.0, Click(CAFE)),
        // The new address replaced the two that were ahead.
        7 => (cafe, 802.0, Do(Command::Reload)),
        8 => (cafe, 802.0, Do(Command::Back)),
        9 => ("", 0.0, Click(NOWHERE)),
        10 => (
            "#nowhere",
            0.0,
            Do(Command::Navigate(format!("{SECTIONS}#moon"))),
        ),
        // The address field leads to parts too.
        11 => ("#moon", 593.0, End),
        _ => return Err("Too many steps".into()),
    };
    let marks = p.marks.clone();
    let s = p.s()?;
    let tab = s.tabs.active().ok_or("No tab")?;
    if tab.url != format!("{SECTIONS}{part}") || tab.title != "Sections" {
        return Ok(());
    }
    let is_jump = !matches!(phase, 2 | 8);
    if is_jump && tab.content.state.loading {
        return Err(format!("Phase {phase} loaded the page again"));
    }
    let Some((own, scroll, rows)) = own_page_rows(s) else {
        return Ok(());
    };
    // Letters can be a fraction of a pixel off at another display scale.
    if (scroll - y).abs() > 1.0 {
        return Ok(());
    }
    if y == 0.0 && phase > 2 && marks.get(1..) != Some(&rows[..]) {
        // The picture comes a moment after the position.
        return Ok(());
    }
    let process = own.process_number().ok_or("No page process")? as usize;
    if phase > 2 && (process == marks[0]) != is_jump {
        return Err(format!("Phase {phase}: the page process is wrong"));
    }
    let list = own.list_for_tests();
    if phase == 11 {
        let parts = ["", "#nowhere", "#moon"].map(|part| format!("{SECTIONS}{part}"));
        if list[1..] != parts {
            return Err(format!("The list is {list:?}"));
        }
    }
    match phase {
        2 => p.marks = std::iter::once(process).chain(rows).collect(),
        8 => p.marks[0] = process,
        _ => {}
    }
    match next {
        Click(link) => click(p.s()?, link)?,
        Do(command) => p.command(el, 0, command)?,
        End => {
            p.log.push("own engine: parts of a page".into());
            p.done = true;
            el.exit();
        }
    }
    p.next();
    Ok(())
}

/// Seam 4 of links to a part of the page.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_goes_to_parts_of_a_page() {
    let (root, _) = run("own-engine-sections", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
