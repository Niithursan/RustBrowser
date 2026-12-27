//! Find in page in an own-engine tab, from the keyboard and the page's menu to the bar in the
//! toolbar page and the marks in the picture, on a page of which some never comes.
use super::super::own_marking::{control, send};
use super::*;
use crate::own_tab::NOTHING_TO_SEARCH;
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetParent, IsChild, PostMessageW, WM_KEYUP,
        WM_RBUTTONDOWN, WM_RBUTTONUP,
    },
};

const FIND: &str = "https://page.example/find";
const VK_ESCAPE: usize = 0x1B;
const YELLOW: [u8; 3] = [255, 255, 0];
const ORANGE: [u8; 3] = [255, 150, 50];

/// Letters are 6 CSS pixels wide and lines 20 high. The last words are not read before the
/// page's end, which never comes.
pub(super) fn answer() -> Reply {
    let html = "<!DOCTYPE html><title>Find</title>\
        <style>body{margin:0;font:10px/20px monospace}p{margin:0}</style>\
        <p>cat Cat</p><p>dog</p><div style=height:3000px></div><p>c&acirc;t</p>\
        <div style=height:3000px></div><p>These last words make sure that all before was read.</p>";
    let head =
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 9000\r\n\r\n";
    Reply::Stall([head, html].concat().into_bytes())
}

/// The bar: its words, what it says, whether its field has the keyboard, and its corner and
/// size; `null` without one.
const BAR: &str = "(()=>{const b=document.getElementById('find-panel');if(b.hidden)return 'null';const q=document.getElementById('find-query'),r=b.getBoundingClientRect();return JSON.stringify([q.value,document.getElementById('find-count').textContent,document.hasFocus()&&document.activeElement===q,[r.left,r.top,r.width,r.height]])})()";

type Bar = Option<(String, String, bool, [f64; 4])>;

/// Whether the toolbar page shows this bar; asks again until it does.
fn bar_is(p: &mut Probe, is_it: impl Fn(&Bar) -> bool) -> Result<bool, String> {
    let Some(answer) = toolbar_answer(p) else {
        return Ok(false);
    };
    let bar: Bar = serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"))?;
    if !is_it(&bar) {
        p.log = vec![format!("the last bar was {answer}")];
        ask_toolbar(p, BAR)?;
        return Ok(false);
    }
    // All of it shows, and nothing else does over the page.
    let area = p.s()?.find_area.get();
    let is_shown = match (&bar, area) {
        (Some((.., [x, y, width, height])), Some(area)) => {
            [area.x, area.y, area.width, area.height] == [*x, *y, *width, *height]
        }
        (None, None) => true,
        _ => false,
    };
    if !is_shown {
        p.log = vec![format!("the bar {answer} is cut to {area:?}")];
        ask_toolbar(p, BAR)?;
    }
    Ok(is_shown)
}

/// The bar with these words, saying this.
fn says(p: &mut Probe, words: &str, text: &str) -> Result<bool, String> {
    bar_is(p, |bar| {
        bar.as_ref()
            .is_some_and(|bar| bar.0 == words && bar.1 == text)
    })
}

fn is_closed(p: &mut Probe) -> Result<bool, String> {
    bar_is(p, Option::is_none)
}

/// Types these words in place of those in the field.
fn type_words(p: &mut Probe, words: &str) -> Result<(), String> {
    ask_toolbar(
        p,
        &format!(
            "(()=>{{const q=document.getElementById('find-query');q.value='{words}';q.dispatchEvent(new Event('input',{{bubbles:true}}))}})()"
        ),
    )?;
    ask_toolbar(p, BAR)
}

fn press_in_field(p: &mut Probe, key: &str, shift: bool) -> Result<(), String> {
    ask_toolbar(
        p,
        &format!(
            "document.getElementById('find-query').dispatchEvent(new KeyboardEvent('keydown',{{key:'{key}',shiftKey:{shift},bubbles:true,cancelable:true}}))"
        ),
    )?;
    ask_toolbar(p, BAR)
}

/// Presses Escape as the person does: the browser gets the key before the toolbar page.
fn press_escape_in_front(s: &Session) -> Result<(), String> {
    let mut front = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: reads which window has the keyboard; the key goes only to one inside this
    // fixture's own window.
    unsafe {
        GetGUIThreadInfo(0, &mut front).map_err(|e| e.to_string())?;
        let focus = front.hwndFocus;
        let window = GetParent(own(s, |own| own.area().hwnd())?).map_err(|e| e.to_string())?;
        expect(
            "The toolbar page lost the keyboard to another program",
            IsChild(window, focus).as_bool(),
        )?;
        let key = WPARAM(VK_ESCAPE);
        PostMessageW(Some(focus), WM_KEYDOWN, key, LPARAM(0x0001_0001))
            .and_then(|()| PostMessageW(Some(focus), WM_KEYUP, key, LPARAM(0xC001_0001)))
            .map_err(|e| e.to_string())
    }
}

/// The colour behind a letter of the first line, just below the line's top.
fn behind(s: &Session, letter: f64) -> Result<Option<[u8; 3]>, String> {
    let scale = s.window.scale_factor();
    let [x, y] = [(letter + 0.5) * 6.0, 1.0].map(|at| (at * scale) as u32);
    own(s, |own| own.area().shown_pixel(x, y))
}

fn has_keyboard(s: &Session) -> Result<bool, String> {
    own(s, |own| own.area().is_focused())
}

fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| p.command(el, 0, Command::Navigate(to.into()));
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let (phase, log) = (p.phase, p.log.join("; "));
        let s = p.s()?;
        let (page, notice, menu) = (shown(s), &s.notice, s.menu_open);
        let find = own(s, |own| (own.finding(), own.loading(), own.scroll()));
        return Err(format!(
            "Phase {phase} did not finish: {page:?}, {find:?}, notice {notice:?}, menu {menu}; {log}"
        ));
    }
    let scale = p.s()?.window.scale_factor();
    let click = move |own: &crate::own_tab::OwnTab| {
        send(own, scale, WM_LBUTTONDOWN, 1, (200.0, 50.0));
        send(own, scale, WM_LBUTTONUP, 0, (200.0, 50.0));
    };
    let phase = p.phase;
    match phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.app.session.as_mut().ok_or("No session")?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
        }
        1 if start_page_shown(p.s()?).is_some() => go(p, FIND)?,
        // From the page's menu, while the page loads.
        2 if p.s()?.tabs.active().is_some_and(|tab| tab.title == "Find") => {
            expect("It loads no more", own(p.s()?, |own| own.loading())?)?;
            own(p.s()?, |own| {
                send(own, scale, WM_RBUTTONDOWN, 2, (200.0, 50.0));
                send(own, scale, WM_RBUTTONUP, 0, (200.0, 50.0));
            })?;
        }
        3 if p.s()?.menu_open && p.at.elapsed() > Duration::from_millis(300) => {
            ask_toolbar(p, "document.getElementById('page-menu-find').click()")?;
            ask_toolbar(p, BAR)?;
        }
        4 if bar_is(p, |bar| {
            bar.as_ref()
                .is_some_and(|bar| bar.0.is_empty() && bar.1.is_empty() && bar.2)
        })? =>
        {
            type_words(p, "zebra")?;
        }
        5 if says(p, "zebra", "Searching…")? => type_words(p, "cat")?,
        6 if says(p, "cat", "1 of 3")?
            && behind(p.s()?, 0.0)? == Some(ORANGE)
            && behind(p.s()?, 4.0)? == Some(YELLOW) =>
        {
            press_in_field(p, "Enter", true)?;
        }
        // Wrapped round to the last one, far down the page.
        7 if says(p, "cat", "3 of 3")? && own(p.s()?, |own| own.scroll())? > 1000.0 => {
            press_in_field(p, "Enter", false)?;
        }
        8 if says(p, "cat", "1 of 3")? => own(p.s()?, click)?,
        // The page has the keyboard and the bar stays.
        9 if has_keyboard(p.s()?)? => {
            own(p.s()?, |own| {
                send(own, 1.0, WM_KEYDOWN, VK_F3 as usize, (0.0, 0.0))
            })?;
            ask_toolbar(p, BAR)?;
        }
        10 if says(p, "cat", "2 of 3")? => {
            ask_toolbar(p, "document.getElementById('more').click()")?;
        }
        11 if p.s()?.menu_open && p.s()?.menu_area.is_some() => ask_toolbar(p, BAR)?,
        // Escape closes the menu alone.
        12 if says(p, "cat", "2 of 3")? => {
            p.command(el, 0, Command::Escape)?;
            ask_toolbar(p, "closeDropdown(true)")?;
        }
        13 if !p.s()?.menu_open => ask_toolbar(p, BAR)?,
        14 if says(p, "cat", "2 of 3")? => {
            p.command(el, 0, Command::CycleTab(true))?;
            ask_toolbar(p, BAR)?;
        }
        // Words typed just before the tab was left still belong to its page.
        15 if is_closed(p)? => {
            let tab = p.s()?.tabs.items.iter().find(|tab| tab.title == "Find");
            let tab = Some(tab.ok_or("No tab with the page")?.id);
            let (text, forward) = ("DOG".into(), true);
            p.command(el, 0, Command::FindText { text, tab, forward })?;
            p.command(el, 0, Command::CycleTab(true))?;
            ask_toolbar(p, BAR)?;
        }
        // Escape on the page closes the bar, as it does in its field, and only the next one
        // stops the page.
        16 if says(p, "DOG", "1 of 1")? && has_keyboard(p.s()?)? => {
            own(p.s()?, |own| {
                send(own, 1.0, WM_KEYDOWN, VK_ESCAPE, (0.0, 0.0))
            })?;
            ask_toolbar(p, BAR)?;
        }
        // The match is marked text now, which is what to look for next.
        17 if is_closed(p)? => {
            expect("The page lost the keyboard", has_keyboard(p.s()?)?)?;
            p.command(el, 0, Command::FindInPage)?;
            ask_toolbar(p, BAR)?;
        }
        18 if says(p, "dog", "1 of 1")? => {
            press_escape_in_front(p.s()?)?;
            ask_toolbar(p, BAR)?;
        }
        19 if is_closed(p)? && has_keyboard(p.s()?)? => {
            expect("It was stopped", own(p.s()?, |own| own.loading())?)?;
            own(p.s()?, |own| {
                send(own, 1.0, WM_KEYDOWN, VK_ESCAPE, (0.0, 0.0))
            })?;
        }
        20 if !own(p.s()?, |own| own.loading())? => {
            own(p.s()?, |own| control(own, u16::from(b'F')))?;
            ask_toolbar(p, BAR)?;
        }
        // Words for a page that does not answer say nothing until it does.
        21 if says(p, "dog", "1 of 1 in the part shown")? => {
            own(p.s()?, |own| own.suspend_for_tests(true))?;
            type_words(p, "cat")?;
        }
        22 if own(p.s()?, |own| own.hung())? && says(p, "cat", "")? => {
            expect("No question about the page", p.s()?.menu_open)?;
            own(p.s()?, |own| own.suspend_for_tests(false))?;
            ask_toolbar(p, BAR)?;
        }
        // On from the match that was in view.
        23 if !p.s()?.menu_open && says(p, "cat", "3 of 3 in the part shown")? => {
            type_words(p, "dog")?;
        }
        24 if says(p, "dog", "1 of 1 in the part shown")? => {
            hold_back(true);
            go(p, "https://page.example/held-page")?;
            ask_toolbar(p, BAR)?;
        }
        // At once, before that answers.
        25 if is_closed(p)? => {
            p.command(el, 0, Command::FindInPage)?;
            let notice = &p.s()?.notice;
            expect(notice, notice.contains(NOTHING_TO_SEARCH))?;
            p.command(el, 0, Command::Stop)?;
            // Nothing is marked, so the last words are back.
            own(p.s()?, click)?;
            p.command(el, 0, Command::FindInPage)?;
            ask_toolbar(p, BAR)?;
        }
        26 if says(p, "dog", "1 of 1 in the part shown")? => {
            hold_back(false);
            p.command(el, 0, Command::Reload)?;
            ask_toolbar(p, BAR)?;
        }
        27 if is_closed(p)? => go(p, "https://nowhere.test/")?,
        28 if own(p.s()?, |own| own.refused())? == Some(Refusal::NameNotFound) => {
            p.command(el, 0, Command::FindInPage)?;
            expect(
                "No notice",
                p.s()?.notice.contains("require a website page"),
            )?;
            p.log = vec!["own engine: find in page".into()];
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

/// Seam 3 of find in page.
#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_finds_in_a_page() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-finding", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
