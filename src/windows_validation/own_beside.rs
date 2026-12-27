//! Links that open beside the page, and the browser's menus for a page and its links, from
//! Windows' messages to the tabs and the toolbar page.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
};

const BESIDE: &str = "https://page.example/beside";
const STORY: &str = "https://page.example/story";
const VK_APPS: usize = 0x5D;
const VK_F10: usize = 0x79;

/// Its links stand one below the other from the top, each [`LINK_HEIGHT`] tall.
pub(super) fn html() -> &'static str {
    "<a href=/story>story</a><a href=/second target=_blank>second</a>\
     <a href=mailto:someone@page.example>mail</a><div style=height:4000px></div>"
}

/// The middle of the link with this number, or of what is below them.
fn row(number: usize) -> (f64, f64) {
    (20.0, (number as f64 + 0.5) * LINK_HEIGHT)
}

fn send(s: &Session, message: u32, wparam: usize, (x, y): (f64, f64)) -> Result<(), String> {
    let scale = s.window.scale_factor();
    let [x, y] = [x, y].map(|at| (at * scale).round() as isize);
    let point = LPARAM(y << 16 | x);
    own(s, |own| {
        let window = own.area().hwnd();
        // SAFETY: sends a message to this thread's own window.
        unsafe { SendMessageW(window, message, Some(WPARAM(wparam)), Some(point)) };
    })
}

fn right_click(s: &Session, at: (f64, f64)) -> Result<(), String> {
    send(s, WM_RBUTTONDOWN, 0x0002, at)?;
    send(s, WM_RBUTTONUP, 0, at)
}

/// Presses F10 as if Shift were held.
fn shift_f10(s: &Session) -> Result<(), String> {
    let mut keys = [0u8; 256];
    // SAFETY: reads and changes this thread's own copy of the keyboard's state.
    let _ = unsafe { GetKeyboardState(&mut keys) };
    let before = keys;
    keys[usize::from(VK_SHIFT.0)] = 0x80;
    // SAFETY: as above.
    let _ = unsafe { SetKeyboardState(&keys) };
    let sent = send(s, WM_SYSKEYDOWN, VK_F10, (0.0, 0.0));
    // SAFETY: as above; puts it back.
    let _ = unsafe { SetKeyboardState(&before) };
    sent
}

/// The menu that is open: its name, its items (one that cannot be chosen in brackets), the
/// item with the keyboard, its corner, and whether all of it is in view.
const MENU: &str = "(()=>{const m=[...document.querySelectorAll('.dropdown[role=menu]')].find(m=>!m.hidden);if(!m)return JSON.stringify(null);const r=m.getBoundingClientRect(),t=b=>b.disabled?'('+b.textContent+')':b.textContent;return JSON.stringify([m.getAttribute('aria-label'),[...m.querySelectorAll('[role=menuitem]')].filter(b=>!b.hidden).map(t),document.hasFocus()?document.activeElement.textContent:'',Math.round(r.left),Math.round(r.top),r.right<=innerWidth-7&&r.bottom<=innerHeight-7])})()";

type Menu = (String, Vec<String>, String, i32, i32, bool);

/// The open menu once the toolbar page says; asks again until `is_it`.
fn menu_open(p: &mut Probe, is_it: impl Fn(&Menu) -> bool) -> Result<Option<Menu>, String> {
    let Some(answer) = toolbar_answer(p) else {
        return Ok(None);
    };
    let menu: Option<Menu> = serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"))?;
    if let Some(menu) = menu.filter(is_it) {
        return Ok(Some(menu));
    }
    p.log = vec![format!("the last menu was {answer}")];
    ask_toolbar(p, MENU)?;
    Ok(None)
}

/// Whether the menu with these items is open, inside the window, with the keyboard on the
/// first that can be chosen, and its corner at this point of the page area.
fn offers(p: &mut Probe, name: &str, items: &[&str], at: (f64, f64)) -> Result<bool, String> {
    let s = p.s()?;
    let plan = s.current_layout();
    let page = plan.page.ok_or("No page area")?;
    let corner = (page.0 - plan.toolbar.0 + at.0, page.1 + at.1);
    let first = items.iter().find(|item| !item.starts_with('('));
    let first = first.copied().unwrap_or_default().to_owned();
    let is_it = |menu: &Menu| {
        let is_near = |a: i32, b: f64| (f64::from(a) - b).abs() <= 1.0;
        menu.0 == name
            && menu.1 == items
            && menu.2 == first
            && is_near(menu.3, corner.0)
            && is_near(menu.4, corner.1)
            && menu.5
    };
    Ok(menu_open(p, is_it)?.is_some())
}

/// Whether no menu is open and the page area has the keyboard again.
fn has_closed(p: &mut Probe) -> Result<bool, String> {
    let is_open = p.s()?.menu_open;
    Ok(!is_open && own(p.s()?, |own| own.area().is_focused())?)
}

pub(super) fn choose(p: &mut Probe, item: &str) -> Result<(), String> {
    eval_toolbar(p, &format!("document.getElementById('{item}').click()"))
}

/// The marks: the tab with the links, and how many tabs there were before.
fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let phase = p.phase;
    if phase > 0 && p.at.elapsed() > STALLED {
        let log = p.log.join("; ");
        let s = p.s()?;
        let tabs = s.tabs.items.iter().map(|tab| (&tab.url, &tab.title));
        let tabs: Vec<_> = tabs.collect();
        return Err(format!(
            "Phase {phase} did not finish: {:?}, tabs {tabs:?}, menu open {}, notice {:?}; {log}",
            shown(s),
            s.menu_open,
            s.notice,
        ));
    }
    let is_loaded = |s: &Session, url: &str| shown(s).is_some_and(|page| page.0 == url);
    let link = [
        "Open link in new tab",
        "Open link in system engine",
        "Copy link address",
    ];
    match phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
        }
        1 if start_page_shown(p.s()?).is_some() => {
            p.command(el, 0, Command::Navigate(BESIDE.into()))?;
        }
        // Ctrl and a click.
        2 if is_loaded(p.s()?, BESIDE) => {
            let s = p.s()?;
            let tab = s.tabs.active().ok_or("No tab")?.id as usize;
            let count = s.tabs.items.len();
            send(s, WM_LBUTTONDOWN, 0x0001 | 0x0008, row(0))?;
            send(s, WM_LBUTTONUP, 0x0008, row(0))?;
            p.marks = vec![tab, count];
        }
        // The middle button.
        3 if opened_behind(p, "Story")? => {
            send(p.s()?, WM_MBUTTONDOWN, 0x0010, row(1))?;
            send(p.s()?, WM_MBUTTONUP, 0, row(1))?;
        }
        // A link that asks for a new window.
        4 if opened_behind(p, "Second")? => {
            send(p.s()?, WM_LBUTTONDOWN, 0x0001, row(1))?;
            send(p.s()?, WM_LBUTTONUP, 0, row(1))?;
        }
        5 if is_loaded(p.s()?, "https://page.example/second") => {
            let s = p.s()?;
            expect("It has no picture", shown(s).unwrap().2 == BLUE)?;
            expect("Not one new tab", s.tabs.items.len() == p.marks[1] + 1)?;
            p.command(el, 0, Command::CloseActive)?;
        }
        6 if is_loaded(p.s()?, BESIDE) => {
            let tab = p.s()?.tabs.active().map(|tab| tab.id as usize);
            expect("Closing it led elsewhere", tab == Some(p.marks[0]))?;
            right_click(p.s()?, row(0))?;
            ask_toolbar(p, MENU)?;
        }
        7 if offers(p, "Link", &link, row(0))? => choose(p, "link-menu-copy")?,
        8 if has_closed(p)? => {
            let copied = crate::native_clipboard::read_text().map_err(|e| e.to_string())?;
            if copied != STORY {
                return Err(format!("It copied {copied:?}"));
            }
            right_click(p.s()?, row(0))?;
            ask_toolbar(p, MENU)?;
        }
        9 if offers(p, "Link", &link, row(0))? => choose(p, "link-menu-open")?,
        10 if opened_behind(p, "Story")? && has_closed(p)? => {
            right_click(p.s()?, row(0))?;
            ask_toolbar(p, MENU)?;
        }
        11 if offers(p, "Link", &link, row(0))? => choose(p, "link-menu-system")?,
        12 => {
            let from = p.marks[0] as TabId;
            let s = p.s()?;
            let tab = s.tabs.active().ok_or("No tab")?;
            if tab.id == from {
                return Ok(());
            }
            expect(
                "Not in the system engine",
                tab.content.engine.own().is_none(),
            )?;
            expect("Another address", tab.url == STORY)?;
            p.command(el, 0, Command::SelectTab(from))?;
        }
        // Nothing opens it, but its address can be copied.
        13 if is_loaded(p.s()?, BESIDE) && has_closed(p)? => {
            right_click(p.s()?, row(2))?;
            ask_toolbar(p, MENU)?;
        }
        14 if offers(
            p,
            "Link",
            &["(Open link in new tab)", "Copy link address"],
            row(2),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
        }
        15 if has_closed(p)? => {
            right_click(p.s()?, row(4))?;
            ask_toolbar(p, MENU)?;
        }
        16 if offers(p, "Page", &PAGE_MENU, row(4))? => {}
        // A press on the page closes it, once it is not taken for the browser's own doing.
        17 if p.at.elapsed() > MENU_FOCUS_GRACE + Duration::from_millis(200) => {
            send(p.s()?, WM_LBUTTONDOWN, 0x0001, row(4))?;
            send(p.s()?, WM_LBUTTONUP, 0, row(4))?;
        }
        18 if has_closed(p)? => {
            shift_f10(p.s()?)?;
            ask_toolbar(p, MENU)?;
        }
        19 if offers(p, "Page", &PAGE_MENU, (8.0, 8.0))? => choose(p, "page-menu-back")?,
        20 if start_page_shown(p.s()?).is_some() && has_closed(p)? => {
            send(p.s()?, WM_KEYUP, VK_APPS, (0.0, 0.0))?;
            ask_toolbar(p, MENU)?;
        }
        // The system engine opens no test page.
        21 if offers(
            p,
            "Page",
            &["(Back)", "Forward", "Reload", "Select all", "Find in page"],
            (8.0, 8.0),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
        }
        // In the corner there is no room to the right of the pointer or below it.
        22 if has_closed(p)? => {
            let s = p.s()?;
            let page = s.current_layout().page.ok_or("No page area")?;
            right_click(s, (page.2 - 4.0, page.3 - 4.0))?;
            ask_toolbar(p, MENU)?;
        }
        23 if menu_open(p, |menu| menu.0 == "Page" && menu.5)?.is_some() => {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
        }
        24 if has_closed(p)? => p.command(el, 0, Command::Navigate(BESIDE.into()))?,
        // The keyboard's menu opens while the page is still asked about the pointer's.
        25 if is_loaded(p.s()?, BESIDE) => {
            right_click(p.s()?, row(0))?;
            shift_f10(p.s()?)?;
            ask_toolbar(p, MENU)?;
        }
        26 if offers(p, "Page", &PAGE_MENU, (8.0, 8.0))? => {}
        27 if p.at.elapsed() > Duration::from_millis(500) => ask_toolbar(p, MENU)?,
        28 if offers(p, "Page", &PAGE_MENU, (8.0, 8.0))? => {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
        }
        // A page that the person has just left opens nothing.
        29 if has_closed(p)? => {
            let s = p.s()?;
            send(s, WM_LBUTTONDOWN, 0x0001, row(1))?;
            send(s, WM_LBUTTONUP, 0, row(1))?;
            let (first, count) = (s.tabs.items[0].id, s.tabs.items.len());
            p.marks = vec![p.marks[0], count, first as usize];
            p.command(el, 0, Command::SelectTab(first))?;
        }
        30 if p.at.elapsed() > Duration::from_millis(700) => {
            let [from, count, first] = p.marks[..] else {
                return Err("No marks".into());
            };
            let s = p.s()?;
            expect("It opened a tab", s.tabs.items.len() == count)?;
            let selected = s.tabs.active().map(|tab| tab.id as usize);
            expect("It changed the tab", selected == Some(first))?;
            p.command(el, 0, Command::SelectTab(from as TabId))?;
        }
        // The menu goes with what it is about: here a file that turns out to be no page.
        31 if is_loaded(p.s()?, BESIDE) => {
            hold_back(true);
            let file = "https://page.example/held-file".into();
            p.command(el, 0, Command::Navigate(file))?;
        }
        32 if asked("GET /held-file ") == 1 => {
            right_click(p.s()?, row(4))?;
            ask_toolbar(p, MENU)?;
        }
        33 if menu_open(p, |menu| menu.0 == "Page")?.is_some() => hold_back(false),
        34 if own(p.s()?, |own| own.refused().is_some())? && !p.s()?.menu_open => {
            ask_toolbar(p, "document.activeElement.id")?;
        }
        35 => match toolbar_answer(p) {
            Some(id) if id == "instead-title" => {
                p.log = vec!["own engine: links beside the page and its menus".into()];
                p.done = true;
                el.exit();
            }
            Some(id) => {
                p.log = vec![format!("the keyboard is on {id:?}")];
                return ask_toolbar(p, "document.activeElement.id");
            }
            None => return Ok(()),
        },
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

const PAGE_MENU: [&str; 6] = [
    "Back",
    "(Forward)",
    "Reload",
    "Select all",
    "Find in page",
    "Open page in system engine",
];

/// Whether one more tab is there with this page, loaded but never drawn, behind the one with
/// the links, which still has the keyboard.
fn opened_behind(p: &mut Probe, title: &str) -> Result<bool, String> {
    let [from, before] = p.marks[..] else {
        return Err("No marks".into());
    };
    let s = p.s()?;
    let count = s.tabs.items.len();
    if count == before {
        return Ok(false);
    }
    let selected = s.tabs.active().map(|tab| tab.id as usize);
    expect("Another tab was selected", selected == Some(from))?;
    expect("Not one new tab", count == before + 1)?;
    let tab = s.tabs.items.last().ok_or("No tab")?;
    let own = tab.content.engine.own().ok_or("Not in the own engine")?;
    if tab.title != title || own.loading() || tab.content.state.loading {
        return Ok(false);
    }
    let has_picture = own.with_picture(|picture| picture.is_some());
    expect("It was drawn", !has_picture && !own.area().is_visible())?;
    p.marks[1] = count;
    Ok(true)
}

/// Seam 3 of links in new tabs and the menus of a page.
#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_opens_links_beside_and_has_menus() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-beside", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
