//! The ways into the own engine and back out: WebView2's right-click menu, the tab menu, the
//! site panel, the hang prompt and Ctrl+P. Each opens a new tab and leaves the one it is
//! chosen in as it was.
use super::{beside::choose, *};
use crate::native_menu::{OPEN_LINK, OPEN_PAGE};
use rust_browser::own_place::Refusal;
use std::{cell::RefCell, rc::Rc};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, ContextMenuRequestedEventHandler,
    Microsoft::Web::WebView2::Win32::{ICoreWebView2_11, ICoreWebView2ContextMenuItem},
    take_pwstr,
};
use windows::core::{HSTRING, Interface, PWSTR};

const LINKED: &str = "https://page.example/story";
const TALL: &str = "https://page.example/tall";
const UNNAMED: &str = "https://unnamed.example/";
const HELD: &str = "https://page.example/held-page";
const NOTICE: &str = "(()=>{const b=document.getElementById('notice-way');return JSON.stringify([document.getElementById('notice').textContent,b.hidden?'':b.textContent])})()";

/// The items of the last menu WebView2 was about to open, by name and label, and the label
/// of the one to choose in the next.
#[derive(Default)]
struct Menus {
    last: Option<Vec<(String, String)>>,
    choose: &'static str,
}

thread_local! {
    static MENUS: Rc<RefCell<Menus>> = Rc::default();
}

fn name_and_label(item: &ICoreWebView2ContextMenuItem) -> windows::core::Result<(String, String)> {
    let (mut name, mut label) = (PWSTR::null(), PWSTR::null());
    // SAFETY: reads a live menu item on its UI thread; `take_pwstr` frees both texts.
    unsafe {
        item.Name(&mut name)?;
        item.Label(&mut label)?;
    }
    Ok((take_pwstr(name), take_pwstr(label)))
}

/// Reads every menu of the selected tab's website after the browser added to it, and chooses
/// from it in place of a person. No menu opens.
fn watch_menus(s: &Session) -> Result<(), String> {
    let view = s.tabs.active().ok_or("No tab")?.content.engine.web();
    let menus = MENUS.with(Rc::clone);
    let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut menus = menus.borrow_mut();
        let mut read = Vec::new();
        // SAFETY: the live menu of this event, on its UI thread.
        unsafe {
            args.SetHandled(true)?;
            let items = args.MenuItems()?;
            let mut count = 0;
            items.Count(&mut count)?;
            for index in 0..count {
                let item = items.GetValueAtIndex(index)?;
                let (name, label) = name_and_label(&item)?;
                if !menus.choose.is_empty() && label == menus.choose {
                    let mut command = 0;
                    item.CommandId(&mut command)?;
                    args.SetSelectedCommandId(command)?;
                }
                read.push((name, label));
            }
        }
        menus.last = Some(read);
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: registered against this fixture's own live view on its UI thread.
    unsafe {
        view.view
            .webview()
            .cast::<ICoreWebView2_11>()
            .and_then(|core| core.add_ContextMenuRequested(&handler, &mut token))
    }
    .map_err(|e| e.to_string())
}

/// Right-clicks the selected tab's website, over its link or beside it, and chooses the item
/// with this label, if any.
fn right_click_website(s: &Session, on_link: bool, choose: &'static str) -> Result<(), String> {
    MENUS.with(|menus| *menus.borrow_mut() = Menus { last: None, choose });
    let y = if on_link { 30 } else { 200 };
    let view = s.tabs.active().ok_or("No tab")?.content.engine.web();
    for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 2), ("mouseReleased", 0)] {
        let event = serde_json::json!({ "type": kind, "x": 40, "y": y, "button": "right",
            "buttons": buttons, "clickCount": 1 });
        // SAFETY: a UI-thread call on this fixture's own view.
        unsafe {
            view.view.webview().CallDevToolsProtocolMethod(
                &HSTRING::from("Input.dispatchMouseEvent"),
                &HSTRING::from(event.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            )
        }
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The name of the item right above the one with this label in the last menu, once it was
/// about to open; "none" where it has no such item.
fn above(label: &str) -> Option<String> {
    MENUS.with(|menus| {
        let menus = menus.borrow();
        let items = menus.last.as_ref()?;
        let at = items.iter().position(|item| item.1 == label);
        Some(match at {
            Some(at) if at > 0 => items[at - 1].0.clone(),
            Some(_) => "first".into(),
            None => "none".into(),
        })
    })
}

/// Whether the menu of the website's link was about to open. A page that just loaded may not
/// take the mouse yet, so this clicks again every two seconds, each of which the log notes;
/// nothing is chosen.
fn link_menu_came(p: &mut Probe) -> Result<bool, String> {
    let of_link = MENUS.with(|menus| {
        let menus = menus.borrow();
        let mut items = menus.last.iter().flatten();
        items.any(|item| item.0 == "openLinkInNewWindow")
    });
    let clicks = 1 + p.at.elapsed().as_secs() as usize / 2;
    if !of_link && p.log.len() < clicks {
        p.log.push("right-clicked".into());
        right_click_website(p.s()?, true, "")?;
    }
    Ok(of_link)
}

/// A page of the website with one link, for the selected tab of the system engine.
fn put_link(s: &Session) -> Result<(), String> {
    let html = format!(
        "document.body.innerHTML='<a href=\"{LINKED}\" style=\"position:fixed;left:0;top:0;width:300px;height:60px;background:#ddd\">link</a>'"
    );
    let view = s.tabs.active().ok_or("No tab")?.content.engine.web();
    view.view.evaluate_script(&html).map_err(|e| e.to_string())
}

/// The engine word, then the open site panel: its heading, whether it tells of the own
/// engine, and its buttons. Presses the word if it shows, else the lock.
const SITE: &str = "(()=>{const g=id=>document.getElementById(id),w=g('engine-word'),p=g('site-panel');if(p.hidden)(w.hidden?g('security'):w).click();const t=e=>e.offsetParent?e.textContent:'';return JSON.stringify([t(w),g('site-title').textContent,/draws the pages in this tab.*Scripts are off.*no cookies/.test(t(g('site-own-engine'))),[...p.querySelectorAll('button')].map(t).filter(Boolean)])})()";

/// Opens the menu of the tab with this number and reads its item for the other engine.
fn tab_menu(index: usize) -> String {
    format!(
        "(()=>{{const m=document.getElementById('tab-menu');if(m.hidden)document.querySelectorAll('#tabs .tab')[{index}].dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:40,clientY:20}}));const b=document.getElementById('tab-menu-engine');return JSON.stringify(b.offsetParent&&!b.disabled?b.textContent:'')}})()"
    )
}

/// Whether the toolbar page answers this; asks again until it does.
fn answers(p: &mut Probe, script: &str, expected: serde_json::Value) -> Result<bool, String> {
    let Some(answer) = toolbar_answer(p) else {
        return Ok(false);
    };
    if serde_json::from_str::<serde_json::Value>(&answer).ok() == Some(expected) {
        return Ok(true);
    }
    p.log = vec![format!("the toolbar page last said {answer}")];
    ask_toolbar(p, script)?;
    Ok(false)
}

/// The engine ("own" or "system") and address of every tab, and which is selected.
fn tabs(s: &Session) -> (Vec<(&'static str, String)>, usize) {
    let engine = |own| if own { "own" } else { "system" };
    let tabs = s.tabs.items.iter();
    let tabs = tabs.map(|tab| (engine(tab.content.engine.own().is_some()), tab.url.clone()));
    (tabs.collect(), s.tabs.active_index())
}

/// Whether one more tab is there, selected, in this engine and with this address, while all
/// others are as they were.
fn opened(
    p: &mut Probe,
    before: &[(&'static str, String)],
    tab: (&'static str, &str),
) -> Result<bool, String> {
    let (now, selected) = tabs(p.s()?);
    if now.len() == before.len() {
        return Ok(false);
    }
    let (last, others) = now.split_last().ok_or("No tab")?;
    if others != before || (last.0, last.1.as_str()) != tab || selected != others.len() {
        return Err(format!(
            "Not {tab:?} beside {before:?}, but {now:?}, {selected}"
        ));
    }
    Ok(true)
}

fn refused(s: &Session, by: Refusal) -> bool {
    own(s, |own| own.refused()).ok().flatten() == Some(by)
}

/// The tab with the website is the first, and the one own-engine tab that stays the second.
fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = super::SITE.get().ok_or("No server")?;
    let url = p.url.clone();
    let phase = p.phase;
    if phase > 0 && p.at.elapsed() > STALLED {
        let log = p.log.join("; ");
        let menu = MENUS.with(|menus| menus.borrow().last.clone());
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, notice {:?}, menu {menu:?}; {log}",
            tabs(s),
            s.notice,
        ));
    }
    let website = ("system", url.clone());
    let alone = [website.clone()];
    let both = [website.clone(), ("own", TALL.to_owned())];
    let back_out = "Open in system engine";
    let is_shown = |s: &Session| shown(s).is_some_and(|page| page.0 == TALL);
    match phase {
        0 => p.command(el, 0, Command::Navigate(url))?,
        1 if loaded(&p.s()?.windows[0]) => {
            watch_menus(p.s()?)?;
            put_link(p.s()?)?;
            p.log.clear();
        }
        // Nothing of the own engine shows while its switch is off.
        2 if link_menu_came(p)? => {
            expect("Offered while off", above(OPEN_LINK).unwrap() == "none")?;
            ask_toolbar(p, &tab_menu(0))?;
        }
        3 if answers(p, &tab_menu(0), "".into())? => {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            ask_toolbar(p, SITE)?;
        }
        4 if answers(
            p,
            SITE,
            serde_json::json!(["", "Not encrypted", false, ["Privacy & security"]]),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            p.command(el, 0, Command::SetOwnEngine(true))?;
            right_click_website(p.s()?, true, OPEN_LINK)?;
        }
        // The gate is shut, so it leads to the refusal page.
        5 if opened(p, &alone, ("own", LINKED))? => {
            expect("Not refused", refused(p.s()?, Refusal::GateShut))?;
            expect(
                "Not below the usual items",
                above(OPEN_LINK).as_deref() == Some("openLinkInNewWindow"),
            )?;
            ask_toolbar(p, INSTEAD_PAGE)?;
        }
        6 if instead_page_reads(p, &Refusal::GateShut.page(), LINKED, "instead-title")? => {
            // Closing it leads back to where it came from.
            p.command(el, 0, Command::CloseActive)?;
            expect(
                "Closing it led elsewhere",
                tabs(p.s()?) == (alone.to_vec(), 0),
            )?;
            right_click_website(p.s()?, false, OPEN_PAGE)?;
        }
        7 if opened(p, &alone, ("own", &url))? => {
            expect("Not refused", refused(p.s()?, Refusal::GateShut))?;
            expect(
                "Not below Print",
                above(OPEN_PAGE).as_deref() == Some("print"),
            )?;
            ask_toolbar(p, SITE)?;
        }
        // A refusal page offers the same way out, here too.
        8 if answers(
            p,
            SITE,
            serde_json::json!(["Own engine", "Not connected", true, [back_out]]),
        )? =>
        {
            p.command(el, 0, Command::CloseActive)?;
            ask_toolbar(p, &tab_menu(0))?;
        }
        9 if answers(p, &tab_menu(0), "Open in own engine".into())? => {
            choose(p, "tab-menu-engine")?;
        }
        10 if opened(p, &alone, ("own", &url))? => {
            expect("Not refused", refused(p.s()?, Refusal::GateShut))?;
            p.command(el, 0, Command::CloseActive)?;
            // From here websites open, from our own server.
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
        }
        // No way leads out of a test page.
        11 if start_page_shown(p.s()?).is_some() => {
            p.command(el, 0, Command::PrintPage)?;
            ask_toolbar(p, NOTICE)?;
        }
        12 if answers(p, NOTICE, serde_json::json!([crate::own_tab::NO_PRINT, ""]))? => {
            ask_toolbar(p, SITE)?;
        }
        13 if answers(
            p,
            SITE,
            serde_json::json!(["Own engine", "Browser page", true, []]),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            ask_toolbar(p, &tab_menu(1))?;
        }
        14 if answers(p, &tab_menu(1), "".into())? => {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            p.command(el, 0, Command::OpenInSystemEngine)?;
            let id = p.s()?.tabs.items[1].id;
            p.command(el, 0, Command::OpenInOtherEngine(id))?;
            expect("A test page left its engine", p.s()?.tabs.items.len() == 2)?;
            p.command(el, 0, Command::Navigate(TALL.into()))?;
        }
        // While another address is waited for, Ctrl+P offers neither.
        15 if is_shown(p.s()?) => {
            p.command(el, 0, Command::Navigate(HELD.into()))?;
            p.command(el, 0, Command::PrintPage)?;
            ask_toolbar(p, NOTICE)?;
        }
        16 if answers(p, NOTICE, serde_json::json!([crate::own_tab::NO_PRINT, ""]))? => {
            p.command(el, 0, Command::Stop)?;
        }
        17 if is_shown(p.s()?) => {
            p.command(el, 0, Command::PrintPage)?;
            // Beside another tab the notice has no button.
            p.command(el, 0, Command::SelectIndex(0))?;
            expect(
                "Offered beside another tab",
                p.s()?.way_to_print().is_none(),
            )?;
            p.command(el, 0, Command::SelectIndex(1))?;
            ask_toolbar(p, NOTICE)?;
        }
        18 if answers(
            p,
            NOTICE,
            serde_json::json!([crate::own_tab::NO_PRINT, back_out]),
        )? =>
        {
            choose(p, "notice-way")?;
        }
        19 if opened(p, &both, ("system", TALL))? => {
            expect("The notice stayed", p.s()?.notice.is_empty())?;
            p.command(el, 0, Command::CloseActive)?;
            p.command(el, 0, Command::SelectIndex(1))?;
            ask_toolbar(p, SITE)?;
        }
        20 if answers(
            p,
            SITE,
            serde_json::json!(["Own engine", "Encrypted", true, [back_out]]),
        )? =>
        {
            choose(p, "site-system-engine")?;
        }
        // From the menu of a tab that is not the selected one.
        21 if opened(p, &both, ("system", TALL))? => {
            p.command(el, 0, Command::CloseActive)?;
            p.command(el, 0, Command::SelectIndex(0))?;
            ask_toolbar(p, &tab_menu(1))?;
        }
        22 if answers(p, &tab_menu(1), back_out.into())? => choose(p, "tab-menu-engine")?,
        23 if opened(p, &both, ("system", TALL))? => {
            p.command(el, 0, Command::CloseActive)?;
            p.command(el, 0, Command::SelectIndex(1))?;
        }
        24 if is_shown(p.s()?) => own(p.s()?, |own| own.suspend_for_tests(true))?,
        25 if own(p.s()?, |own| own.hung())? => ask_toolbar(p, HANG)?,
        26 if answers(
            p,
            HANG,
            serde_json::json!([[back_out, "Close page", "Wait"], "hang-wait", true]),
        )? =>
        {
            choose(p, "hang-system")?;
        }
        27 if opened(p, &both, ("system", TALL))? => {
            p.command(el, 0, Command::CloseActive)?;
            p.command(el, 0, Command::SelectIndex(1))?;
            ask_toolbar(p, HANG)?;
        }
        // It was not told to wait, so it is still asked about.
        28 if answers(
            p,
            HANG,
            serde_json::json!([[back_out, "Close page", "Wait"], "hang-wait", true]),
        )? =>
        {
            own(p.s()?, |own| own.suspend_for_tests(false))?;
        }
        29 if is_shown(p.s()?) && !own(p.s()?, |own| own.hung())? => {
            p.command(el, 0, Command::Navigate(UNNAMED.into()))?;
        }
        // Nothing leads past a bad certificate.
        30 if refused(p.s()?, Refusal::CertificateWrongName) => ask_toolbar(p, SITE)?,
        31 if answers(
            p,
            SITE,
            serde_json::json!(["Own engine", "Not connected", true, []]),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            ask_toolbar(p, &tab_menu(1))?;
        }
        32 if answers(p, &tab_menu(1), "".into())? => {
            let id = p.s()?.tabs.items[1].id;
            p.command(el, 0, Command::OpenInOtherEngine(id))?;
            // Turned off, there is no way in, but still the one out.
            p.command(el, 0, Command::SetOwnEngine(false))?;
            let id = p.s()?.tabs.items[0].id;
            p.command(el, 0, Command::OpenInOtherEngine(id))?;
            expect("A tab opened", p.s()?.tabs.items.len() == 2)?;
            // Nor while the site is asked again, or once that is stopped.
            p.command(el, 0, Command::Reload)?;
            p.command(el, 0, Command::OpenInSystemEngine)?;
            expect("A way past it", p.s()?.tabs.items.len() == 2)?;
            p.command(el, 0, Command::Stop)?;
            ask_toolbar(p, SITE)?;
        }
        33 if answers(
            p,
            SITE,
            serde_json::json!(["Own engine", "Not connected", true, []]),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            // Stopped before the site answers, so nothing came from it.
            p.command(el, 0, Command::Navigate(HELD.into()))?;
            p.command(el, 0, Command::Stop)?;
            ask_toolbar(p, SITE)?;
        }
        34 if answers(
            p,
            SITE,
            serde_json::json!(["Own engine", "Not connected", true, [back_out]]),
        )? =>
        {
            press_toolbar_key(p.s()?, "Escape", 27, "")?;
            p.command(el, 0, Command::Navigate(TALL.into()))?;
        }
        35 if is_shown(p.s()?) => {
            let id = p.s()?.tabs.items[1].id;
            p.command(el, 0, Command::OpenInOtherEngine(id))?;
        }
        36 if opened(p, &both, ("system", TALL))? => {
            p.log = vec!["own engine: ways in and out".into()];
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

/// The buttons of the hang prompt, the one with the keyboard, and whether they are in one row.
const HANG: &str = "(()=>{const b=[...document.querySelectorAll('#hang-panel button')].filter(b=>b.offsetParent);return JSON.stringify([b.map(b=>b.textContent),document.activeElement.id,new Set(b.map(b=>b.getBoundingClientRect().top)).size===1])})()";

/// Seam 3 of the ways into the own engine and back out.
#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_ways_in_and_out() {
    super::SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-ways", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

fn private_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let (url, phase) = (p.url.clone(), p.phase);
    if phase > 0 && p.at.elapsed() > STALLED {
        let menu = MENUS.with(|menus| menus.borrow().last.clone());
        return Err(format!(
            "Phase {phase} did not finish: menu {menu:?}; {:?}",
            p.log
        ));
    }
    match phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            expect("Turned on", !p.s()?.settings.own_engine)?;
            p.command(el, 0, Command::Navigate(url))?;
        }
        1 if loaded(&p.s()?.windows[0]) => {
            // As if the switch of the profile were on.
            p.s()?.settings.own_engine = true;
            watch_menus(p.s()?)?;
            put_link(p.s()?)?;
            p.log.clear();
        }
        2 if link_menu_came(p)? => {
            expect("Offered for a link", above(OPEN_LINK).unwrap() == "none")?;
            right_click_website(p.s()?, false, "")?;
        }
        3 if above(OPEN_PAGE).is_some() => {
            expect("Offered for a page", above(OPEN_PAGE).unwrap() == "none")?;
            ask_toolbar(p, &tab_menu(0))?;
        }
        4 if answers(p, &tab_menu(0), "".into())? => {
            let id = p.s()?.tabs.items[0].id;
            p.command(el, 0, Command::OpenInOtherEngine(id))?;
            expect("A tab opened", p.s()?.tabs.items.len() == 1)?;
            p.done = true;
            el.exit();
        }
        _ => return Ok(()),
    }
    p.next();
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_private_windows_have_no_way_into_the_own_engine() {
    let (root, _) = run("private-own-engine", private_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
