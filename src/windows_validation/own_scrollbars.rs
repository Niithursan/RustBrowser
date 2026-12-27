//! The scrollbars of an own-engine tab and the ways to scroll it sideways, from Windows'
//! messages to the picture in the window.
//!
//! Needs the page program (`cargo build -p rust-browser-page`). CI machines run it with
//! `PAGE_LOCKDOWN=appcontainer`.
use super::own_marking::send;
use super::*;
use crate::own_tab::OwnTab;
use windows::Win32::UI::WindowsAndMessaging::{WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL};

const PAGE: [u8; 3] = [0x20, 0x60, 0x40];
/// Over and over, in the page's own colour: it shows only while it is marked.
const LINK: &str = "Words of one link that is the whole page. ";

/// One link of 3000 by 3000 CSS pixels.
fn html() -> Vec<u8> {
    let look = "body{margin:0;background:#206040}
        a{display:block;width:3000px;height:3000px;color:#206040;font:20px/20px monospace}";
    let words = LINK.repeat(500);
    format!("<!DOCTYPE html><title>bars</title><style>{look}</style><a href=boxes>{words}</a>")
        .into_bytes()
}

/// Where the page ends and the bars begin, in screen pixels.
struct Edges {
    right: u32,
    bottom: u32,
    bar: u32,
}

/// Whether the page's own colour goes up to where the bars are, and the bars from there to
/// the edges.
fn shows_bars(own: &OwnTab, at: &Edges) -> bool {
    let is_page = |x, y| own.area().shown_pixel(x, y) == Some(PAGE);
    let (right, bottom, bar) = (at.right, at.bottom, at.bar);
    is_page(right - 1, bottom - 1)
        && [0, bar / 2, bar - 1]
            .iter()
            .all(|by| !is_page(right + by, bottom / 2) && !is_page(right / 2, bottom + by))
}

/// Whether anything but the page's own colour shows on it.
fn has_marks(own: &OwnTab, at: &Edges) -> bool {
    let rows = (0..at.bottom).step_by(7);
    rows.flat_map(|y| (0..at.right).step_by(7).map(move |x| (x, y)))
        .any(|(x, y)| own.area().shown_pixel(x, y) != Some(PAGE))
}

fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const DOWN: usize = 1;
    const SHIFT: usize = 4;
    /// One notch towards the person, or to the left.
    const NOTCH: usize = (-120i16 as u16 as usize) << 16;
    let elapsed = p.at.elapsed();
    let phase = p.phase;
    if phase == 0 {
        p.command(el, 0, Command::SetOwnEngine(true))?;
        p.command(el, 0, Command::NewOwnEngineTab)?;
        p.next();
        return Ok(());
    }
    let tries = p.marks.len() as u64;
    let s = p.s()?;
    let bar = crate::page_area::scrollbar(s.window.scale_factor());
    let title = s.tabs.active().map(|tab| tab.title.clone());
    let title = title.unwrap_or_default();
    if elapsed > STALLED {
        let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
        let state = own.map(|own| (own.scrolled(), own.area().shown_size(), own.stopped()));
        return Err(format!("Phase {phase} did not finish: {title:?} {state:?}"));
    }
    let Some((own, ..)) = own_page_rows(s) else {
        return Ok(());
    };
    if own.loading() {
        return Ok(());
    }
    let (width, height) = own.area().shown_size();
    let at = Edges {
        right: width - bar,
        bottom: height - bar,
        bar,
    };
    let [x, y] = own.scrolled();
    let on_bar = f64::from(at.right + bar / 2);
    let is_same_page = own.address() == test_pages::address("start") && title == "bars";
    let hold_above_thumb = || send(own, 1.0, WM_LBUTTONDOWN, DOWN, (on_bar, 2.0));
    match phase {
        1 => own.load_for_tests(&html()),
        2 if title == "bars" && shows_bars(own, &at) => {
            send(own, 1.0, WM_MOUSEWHEEL, NOTCH | SHIFT, (0.0, 0.0));
        }
        3 if x > 0.0 => {
            if y != 0.0 {
                return Err(format!("Shift and the wheel went down to {y}"));
            }
            send(own, 1.0, WM_MOUSEHWHEEL, NOTCH, (0.0, 0.0));
        }
        4 if x == 0.0 => {
            // Far out of the area while the button is held, then up over the page.
            send(own, 1.0, WM_LBUTTONDOWN, DOWN, (on_bar, 5.0));
            send(own, 1.0, WM_MOUSEMOVE, DOWN, (-300.0, 9000.0));
            send(own, 1.0, WM_LBUTTONUP, 0, (100.0, 100.0));
        }
        5 if y > 0.0 => {
            let scale = s.window.scale_factor() as f32;
            let end = 3000.0 - at.bottom as f32 / scale;
            if (y - end).abs() > 1.0 || x != 0.0 {
                return Err(format!("The thumb went to {x}, {y} and not to {end}"));
            }
        }
        // Everything the drag caused is there by now, as the next picture is.
        6 if shows_bars(own, &at) => {
            if !is_same_page || has_marks(own, &at) {
                return Err("The drag marked text or followed the link".into());
            }
            hold_above_thumb();
        }
        // It takes several screens to get there, each by itself.
        7 if y == 0.0 => {
            send(own, 1.0, WM_LBUTTONUP, 0, (on_bar, 2.0));
            if !is_same_page || has_marks(own, &at) {
                return Err("Holding the bar marked text or followed the link".into());
            }
            own.set_zoom(2.0)?;
        }
        7 => {
            // The computer's own pointer, whose button is up, ends it when Windows tells of
            // it. Then it starts again.
            if elapsed.as_secs() / 2 > tries {
                hold_above_thumb();
                p.marks.push(0);
            }
            return Ok(());
        }
        // The page is twice as large, the bars are not.
        8 if own.zoom() == 2.0 && shows_bars(own, &at) => {
            p.log.push("own engine: scrollbars".into());
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

/// Seam 4 of the page's scrollbars.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_scrollbars_drag_and_scroll_sideways() {
    let (root, _) = run("own-engine-scrollbars", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
