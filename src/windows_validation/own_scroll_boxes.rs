//! Boxes on an own-engine page that scroll on their own: the wheel goes by where Windows says
//! that the pointer is, even if it never told of a move.
//!
//! Needs the page program (`cargo build -p rust-browser-page`). CI machines run it with
//! `PAGE_LOCKDOWN=appcontainer`.
use super::*;
use crate::own_tab::OwnTab;
use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL;
use windows::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};

const PAGE: [u8; 3] = [0x20, 0x60, 0x40];
const START: [u8; 3] = [0x10, 0x20, 0xc0];
const END: [u8; 3] = [0xc0, 0x20, 0x10];

/// A box of 200 by 200 CSS pixels at the corner of a tall page, with 200 more to scroll to.
const HTML: &str = "<!DOCTYPE html><title>box</title><style>
    body { margin: 0; height: 3000px; background: #206040 }
    .box { width: 200px; height: 200px; overflow: auto }
    p { margin: 0; height: 200px; background: #1020c0 } p + p { background: #c02010 }
    </style><div class=box><p></p><p></p></div>";

/// Turns the wheel with the pointer at a point of the page area in CSS pixels, by enough to go
/// 200 of them, towards the person or away.
fn turn(own: &OwnTab, scale: f64, (x, y): (f64, f64), down: bool) {
    let mut at = POINT {
        x: (x * scale) as i32,
        y: (y * scale) as i32,
    };
    let hwnd = own.area().hwnd();
    let by = if down { -120i16 * 20 } else { 120 * 20 };
    // SAFETY: this thread's own window, and a point that outlives the call. This message has
    // the place on the screen.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut at);
        let point = LPARAM((at.y as i16 as u16 as isize) << 16 | at.x as i16 as u16 as isize);
        let turned = WPARAM((by as u16 as usize) << 16);
        SendMessageW(hwnd, WM_MOUSEWHEEL, Some(turned), Some(point));
    }
}

fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let elapsed = p.at.elapsed();
    let phase = p.phase;
    if phase == 0 {
        p.command(el, 0, Command::SetOwnEngine(true))?;
        p.command(el, 0, Command::NewOwnEngineTab)?;
        p.next();
        return Ok(());
    }
    let s = p.s()?;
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
    let scale = s.window.scale_factor();
    let shown = |x: f64, y: f64| {
        let at = ((x * scale) as u32, (y * scale) as u32);
        own.area().shown_pixel(at.0, at.1)
    };
    let [_, y] = own.scrolled();
    let (on_box, beside) = ((50.0, 50.0), (400.0, 50.0));
    match phase {
        1 => own.load_for_tests(HTML.as_bytes()),
        2 if title == "box" && shown(50.0, 50.0) == Some(START) => turn(own, scale, on_box, true),
        3 if y > 0.0 => return Err(format!("The page scrolled to {y} and not the box")),
        3 if shown(50.0, 50.0) == Some(END) => {
            if shown(400.0, 50.0) != Some(PAGE) {
                return Err("More than the box moved".into());
            }
            // The box is at its end, so the page is next.
            turn(own, scale, on_box, true);
        }
        4 if y > 0.0 => turn(own, scale, beside, false),
        // Beside the box the wheel turned the page back and left the box where it was.
        5 if y == 0.0 && shown(50.0, 150.0) == Some(END) => turn(own, scale, on_box, false),
        6 if shown(50.0, 50.0) == Some(START) => {
            p.log.push("own engine: scrolling boxes".into());
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

/// Seam 4 of boxes that scroll on their own.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_scrolls_the_box_under_the_pointer() {
    let (root, _) = run("own-engine-scroll-boxes", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
