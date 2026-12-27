//! Marking text in an own-engine tab with the pointer and the keyboard, from Windows'
//! messages to the picture in the window.
//!
//! Needs the page program (`cargo build -p rust-browser-page`). CI machines run it with
//! `PAGE_LOCKDOWN=appcontainer`.
use super::*;
use crate::own_tab::OwnTab;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetFocus, SetKeyboardState, VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE;

/// Behind marked text on white, and the same without the keyboard.
const BLUE: [u8; 3] = [180, 213, 254];
const GREY: [u8; 3] = [200, 200, 200];

/// Letters are 6 CSS pixels wide and lines 20 high.
fn html(first: &str) -> Vec<u8> {
    let lines: String = (0..200).map(|n| format!("<p>line {n}</p>")).collect();
    let look = "body{margin:0;font:10px/20px monospace}p{margin:0}";
    format!("<!DOCTYPE html><title>{first}</title><style>{look}</style><p>{first}</p><p><a href=boxes>a link to boxes</a></p>{lines}")
        .into_bytes()
}

pub(super) fn send(own: &OwnTab, scale: f64, message: u32, wparam: usize, (x, y): (f64, f64)) {
    let [x, y] = [x, y].map(|at| (at * scale).round() as i16 as u16 as isize);
    let point = LPARAM(y << 16 | x);
    // SAFETY: sends a message to this thread's own window.
    unsafe {
        SendMessageW(
            own.area().hwnd(),
            message,
            Some(WPARAM(wparam)),
            Some(point),
        )
    };
}

/// How many CSS pixels from the left edge are marked in the line at `y`, from and up to,
/// just below the line's top, where no letter reaches.
fn marked(own: &OwnTab, scale: f64, y: f64, color: [u8; 3]) -> Option<(u32, u32)> {
    let row = ((y + 1.0) * scale) as u32;
    let mut marked = (0..own.area().shown_size().0)
        .filter(|&x| own.area().shown_pixel(x, row) == Some(color))
        .map(|x| (f64::from(x) / scale).round() as u32);
    let first = marked.next()?;
    Some((first, marked.next_back().unwrap_or(first) + 1))
}

/// About there: letters start at whole screen pixels.
fn is_at(marked: Option<(u32, u32)>, (from, to): (u32, u32)) -> bool {
    marked.is_some_and(|marked| marked.0.abs_diff(from) <= 1 && marked.1.abs_diff(to) <= 1)
}

/// Presses this key as if Ctrl were held.
pub(super) fn control(own: &OwnTab, key: u16) {
    let mut keys = [0u8; 256];
    // SAFETY: reads and changes this thread's own copy of the keyboard's state, and puts it
    // back.
    unsafe {
        let _ = GetKeyboardState(&mut keys);
        let before = keys;
        keys[usize::from(VK_CONTROL.0)] = 0x80;
        let _ = SetKeyboardState(&keys);
        send(own, 1.0, WM_KEYDOWN, usize::from(key), (0.0, 0.0));
        let _ = SetKeyboardState(&before);
    }
}

fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const DOWN: usize = 1;
    let elapsed = p.at.elapsed();
    let phase = p.phase;
    if phase == 0 {
        p.command(el, 0, Command::SetOwnEngine(true))?;
        p.command(el, 0, Command::NewOwnEngineTab)?;
        p.next();
        return Ok(());
    }
    let mut seen = p.marks.clone();
    let s = p.s()?;
    let scale = s.window.scale_factor();
    let title = s.tabs.active().map(|tab| tab.title.clone());
    let title = title.unwrap_or_default();
    if elapsed > STALLED {
        let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
        let state = own.map(|own| {
            let lines = [0.0, 20.0].map(|y| [BLUE, GREY].map(|color| marked(own, scale, y, color)));
            let at = own.area().shown_pixel(1, (100.0 * scale) as u32);
            (
                own.scroll(),
                own.area().is_focused(),
                own.stopped(),
                lines,
                at,
                scale,
            )
        });
        return Err(format!("Phase {phase} did not finish: {title:?} {state:?}"));
    }
    let Some((own, scroll, _)) = own_page_rows(s) else {
        // Another tab, or a page that is still loading.
        if phase == 9 {
            p.command(el, 0, Command::CycleTab(true))?;
            p.next();
        }
        return Ok(());
    };
    if own.loading() {
        // It takes no input yet.
        return Ok(());
    }
    // Where the drag past the edge began.
    let from = seen.first().map_or(0.0, |&at| at as f32);
    let drag_below = || {
        send(own, scale, WM_LBUTTONDOWN, DOWN, (6.0, 50.0));
        let below = f64::from(own.area().shown_size().1) / scale + 20.0;
        send(own, scale, WM_MOUSEMOVE, DOWN, (6.0, below));
    };
    let line = |y, color| marked(own, scale, y, color);
    let mut kept = None;
    match phase {
        1 => own.load_for_tests(&html("alpha beta gamma")),
        2 if title == "alpha beta gamma" => {
            // A double-click on "beta": the word and the space after it.
            for _ in 0..2 {
                send(own, scale, WM_LBUTTONDOWN, DOWN, (45.0, 10.0));
                send(own, scale, WM_LBUTTONUP, 0, (45.0, 10.0));
                // Windows says so after each.
                send(own, scale, WM_MOUSEMOVE, 0, (45.0, 10.0));
            }
        }
        3 if is_at(line(0.0, BLUE), (36, 66)) => {
            // SAFETY: takes the keyboard from this thread's windows.
            let _ = unsafe { SetFocus(None) };
        }
        4 if is_at(line(0.0, GREY), (36, 66)) => {
            own.area().focus().map_err(|e| e.to_string())?;
            // From the link, over its text.
            send(own, scale, WM_LBUTTONDOWN, DOWN, (12.0, 30.0));
            send(own, scale, WM_MOUSEMOVE, DOWN, (30.0, 30.0));
            send(own, scale, WM_MOUSEMOVE, DOWN, (54.0, 30.0));
            send(own, scale, WM_LBUTTONUP, 0, (54.0, 30.0));
        }
        5 if is_at(line(20.0, BLUE), (12, 54)) => {
            if line(0.0, BLUE).is_some() || own.address() != test_pages::address("start") {
                return Err("The drag kept the old selection or followed the link".into());
            }
            // Down past the lower edge, where the pointer then stays.
            drag_below();
            kept = Some(0);
        }
        6 if scroll <= from + 300.0 => {
            // The computer's own pointer, whose button is up, ends the drag when Windows
            // tells of it. Then it starts again.
            // `seen` has where it began and one more for every start again.
            if elapsed.as_secs() / 2 >= seen.len() as u64 {
                drag_below();
                seen[0] = scroll as usize;
                seen.push(0);
                p.marks = seen;
            }
            return Ok(());
        }
        6 => {
            // The button came up unheard: Windows says so with the next move.
            send(own, scale, WM_MOUSEMOVE, 0, (6.0, 50.0));
        }
        7 if seen.len() < 10 || seen.iter().any(|&at| at != scroll as usize) => {
            // Until it stays where it is for ten looks.
            seen.retain(|&at| at == scroll as usize);
            seen.push(scroll as usize);
            p.marks = seen;
            return Ok(());
        }
        7 => {
            // It stopped, and the lines on the way are marked from their start.
            kept = Some(scroll as usize);
            let marked = line(20.0 - f64::from(scroll % 20.0), BLUE);
            if marked.is_none_or(|(from, to)| from > 1 || to < 36) {
                return Err(format!("While scrolling only {marked:?} was marked"));
            }
            control(own, u16::from(b'A'));
            send(own, scale, WM_KEYDOWN, 0x24, (0.0, 0.0));
        }
        8 if is_at(line(0.0, BLUE), (0, 96)) && scroll == 0.0 => {
            if seen.first().is_none_or(|&at| at <= 300) {
                return Err(format!("The page went back by itself: {seen:?}"));
            }
            p.command(el, 0, Command::NewTab)?;
        }
        // 9 is above.
        10 if is_at(line(0.0, BLUE).or(line(0.0, GREY)), (0, 96)) => {
            own.load_for_tests(&html("other"));
        }
        11 if title == "other" => {
            if line(0.0, BLUE).or(line(0.0, GREY)).is_some() {
                return Err("Another page opened with a selection".into());
            }
            p.log.push("own engine: marking text".into());
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    if let Some(at) = kept {
        p.marks = vec![at];
    }
    p.next();
    Ok(())
}

/// Seam 3 of marking text.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_marks_text() {
    let (root, _) = run("own-engine-marking", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
