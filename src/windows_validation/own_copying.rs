//! Copying marked text of an own-engine tab, from Windows' messages and the menus to
//! Windows' own clipboard.
//!
//! Needs the page program (`cargo build -p rust-browser-page`). CI machines run it with
//! `PAGE_LOCKDOWN=appcontainer`. It puts back the text that was on the clipboard, and does
//! not run while that holds anything else.
use super::own_marking::{control, send};
use super::own_sites::expect;
use super::*;
use crate::native_clipboard::{KeptClipboard, read_text, write_text};
use crate::own_tab::{NOT_COPIED, OwnTab};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_INSERT;
use windows::Win32::UI::WindowsAndMessaging::{WM_RBUTTONDOWN, WM_RBUTTONUP};

const PAGE: &[u8] = b"<!DOCTYPE html><title>copying</title>
    <style>body{margin:0;font:10px/20px monospace}</style>
    <p style=margin:0>one&nbsp;two <a href=boxes>a link</a><p>three<br>fo&shy;ur
    <table><tr><td>a<td>b<tr><td>c<td>d</table><ul><li>item</ul><pre>x  y\n  z</pre>";
/// As Edge copies it, but for the soft hyphen.
const TEXT: &str = "one two a link\r\n\r\nthree\r\nfour\r\n\r\na\tb\r\nc\td\r\nitem\r\nx  y\r\n  z";
/// What is on the clipboard before each copy.
const BEFORE: &str = "was there before";
/// Whether the menu with this name is open.
const OPEN_MENU: &str = "(()=>{const m=[...document.querySelectorAll('.dropdown[role=menu]')].find(m=>!m.hidden);return m?m.getAttribute('aria-label')+':'+[...m.querySelectorAll('[role=menuitem]')].filter(b=>!b.hidden).map(b=>b.textContent).join():''})()";

fn own<T>(s: &Session, act: impl FnOnce(&OwnTab) -> T) -> Result<T, String> {
    let tab = s.tabs.active().and_then(|tab| tab.content.engine.own());
    tab.map(act).ok_or_else(|| "No own-engine tab".into())
}

fn choose(p: &mut Probe, item: &str) -> Result<(), String> {
    eval_toolbar(p, &format!("document.getElementById('{item}').click()"))
}

fn right_click(own: &OwnTab, scale: f64, at: (f64, f64)) {
    send(own, scale, WM_RBUTTONDOWN, 0x0002, at);
    send(own, scale, WM_RBUTTONUP, 0, at);
}

/// Whether this menu is open; asks the toolbar page again until it is.
fn is_open(p: &mut Probe, menu: &str) -> Result<bool, String> {
    let Some(answer) = toolbar_answer(p) else {
        return Ok(false);
    };
    if answer == menu {
        return Ok(true);
    }
    p.log = vec![format!("the last menu was {answer:?}")];
    ask_toolbar(p, OPEN_MENU)?;
    Ok(false)
}

fn clipboard() -> Result<String, String> {
    read_text().map_err(|e| e.to_string())
}

/// Whether the text was copied. It is an error if it was another.
fn has_copied(expected: &str) -> Result<bool, String> {
    let text = clipboard()?;
    if text != BEFORE && text != expected {
        return Err(format!("It copied {text:?}"));
    }
    Ok(text == expected)
}

fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let phase = p.phase;
    let elapsed = p.at.elapsed();
    if phase > 0 && elapsed > STALLED {
        let log = p.log.join("; ");
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} did not finish: notice {:?}, menu open {}, clipboard {:?}; {log}",
            s.notice,
            s.menu_open,
            read_text(),
        ));
    }
    let put_before = || write_text(BEFORE).map_err(|e| e.to_string());
    let scale = p.s()?.window.scale_factor();
    let copy = |own: &OwnTab| control(own, u16::from(b'C'));
    let is_page = |s: &Session| {
        let tab = s.tabs.active().filter(|tab| tab.title == "copying");
        let own = tab.and_then(|tab| tab.content.engine.own());
        own.is_some_and(|own| !own.loading())
    };
    let has_keyboard = |s: &Session| {
        let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
        !s.menu_open && own.is_some_and(|own| !own.loading() && own.area().is_focused())
    };
    match phase {
        0 => {
            put_before()?;
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
        }
        1 if start_page_shown(p.s()?).is_some() => own(p.s()?, |own| own.load_for_tests(PAGE))?,
        2 if is_page(p.s()?) => {
            own(p.s()?, |own| {
                // The address field has the keyboard in a new tab.
                let _ = own.area().focus();
                // Nothing is marked, so nothing is copied.
                copy(own);
                right_click(own, scale, (250.0, 10.0));
            })?;
            ask_toolbar(p, OPEN_MENU)?;
        }
        3 if is_open(p, "Page:Back,Forward,Reload,Select all,Find in page")? => {
            expect("Nothing was copied", clipboard()? == BEFORE)?;
            choose(p, "page-menu-all")?;
        }
        4 if has_keyboard(p.s()?) => own(p.s()?, copy)?,
        5 if has_copied(TEXT)? => {
            put_before()?;
            own(p.s()?, |own| control(own, VK_INSERT.0))?;
        }
        6 if has_copied(TEXT)? => {
            put_before()?;
            own(p.s()?, |own| right_click(own, scale, (3.0, 10.0)))?;
            ask_toolbar(p, OPEN_MENU)?;
        }
        7 if is_open(p, "Selected text:Copy")? => {
            choose(p, "text-menu-copy")?;
        }
        8 if has_copied(TEXT)? && has_keyboard(p.s()?) => {
            put_before()?;
            // Eight letters stand before the link.
            own(p.s()?, |own| right_click(own, scale, (60.0, 10.0)))?;
            ask_toolbar(p, OPEN_MENU)?;
        }
        9 if is_open(p, "Link:Copy,Open link in new tab,Copy link address")? => {
            choose(p, "link-menu-text")?;
        }
        // The answer comes once another tab is looked at.
        10 if has_copied(TEXT)? && has_keyboard(p.s()?) => {
            put_before()?;
            own(p.s()?, |own| {
                own.suspend_for_tests(true);
                copy(own);
                own.pump();
            })?;
            p.command(el, 0, Command::CycleTab(true))?;
            let s = p.s()?;
            let mut tabs = s.tabs.items.iter();
            let tab = tabs.find_map(|tab| tab.content.engine.own());
            tab.ok_or("No own-engine tab")?.suspend_for_tests(false);
        }
        11 if elapsed > Duration::from_millis(2500) => {
            expect("Another tab's text was copied", clipboard()? == BEFORE)?;
            expect("There was a notice", p.s()?.notice.is_empty())?;
            p.command(el, 0, Command::CycleTab(true))?;
        }
        // The page does not answer.
        12 if has_keyboard(p.s()?) => own(p.s()?, |own| {
            own.suspend_for_tests(true);
            copy(own);
        })?,
        13 if p.s()?.notice == NOT_COPIED => {
            let long = Duration::from_millis(1900)..Duration::from_secs(4);
            expect("Not after two seconds", long.contains(&elapsed))?;
            expect("Something was copied", clipboard()? == BEFORE)?;
            own(p.s()?, |own| own.suspend_for_tests(false))?;
        }
        14 if elapsed > Duration::from_millis(500) => {
            expect("The text came too late", clipboard()? == BEFORE)?;
            own(p.s()?, copy)?;
        }
        // It copies again, and what was said before no longer holds.
        15 if has_copied(TEXT)? => {
            expect("The notice stayed", p.s()?.notice.is_empty())?;
            put_before()?;
            own(p.s()?, |own| {
                own.suspend_for_tests(true);
                copy(own);
                own.pump();
            })?;
            p.marks = vec![p.s()?.windows.len()];
            p.command(el, 0, Command::NewWindow)?;
        }
        // The answer comes once the person is in another window.
        16 if p.s()?.windows.len() > p.marks[0] => {
            let mut tabs = p.s()?.windows.iter().flat_map(|window| &window.tabs.items);
            let tab = tabs.find_map(|tab| tab.content.engine.own());
            tab.ok_or("No own-engine tab")?.suspend_for_tests(false);
        }
        17 if elapsed > Duration::from_millis(1000) => {
            expect("Another window's text was copied", clipboard()? == BEFORE)?;
            p.log = vec!["own engine: copying text".into()];
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

/// Seam 3 of copying text.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program, and uses the clipboard"]
fn native_own_engine_copies_text() {
    // Put back also after a failure.
    let _kept = KeptClipboard::new().unwrap();
    let (root, _) = run("own-engine-copying", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
