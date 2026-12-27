//! Pages that want to forward the person by themselves, in an own-engine tab: nothing is
//! followed until "Go to" is pressed in the toolbar page, and then by the rules for links.
use super::*;

const BY_PAGE: &str = "https://page.example/forward-by-page";
const BY_HEADER: &str = "https://page.example/forward-by-header";
const ITSELF: &str = "https://page.example/forward-itself";
const MAIL: &str = "https://page.example/forward-mail";
const LOCAL: &str = "https://page.example/forward-local";
const NOWHERE: &str =
    "This page wants to forward you to an address that the own engine cannot open.";
const TO_OTHER: &str = "This page wants to forward you to other.example.";
const PRESS: &str = "(()=>{document.getElementById('notice-way').click();return '[]'})()";

pub(super) fn answer(target: &str) -> Reply {
    let meta = |content: &str| format!("<meta http-equiv=refresh content='{content}'>");
    match target {
        "/forward-by-page" => page(
            "By page",
            "/kept.css",
            &meta("0; url=https://other.example/new"),
        ),
        "/forward-by-header" => {
            let html = "<!DOCTYPE html><title>By header</title><p>Some words";
            let kind = "text/html\r\nRefresh: 0; url=/second";
            super::answer(kind, html.as_bytes())
        }
        // Both ways of loading itself again after a second.
        "/forward-itself" => {
            let html = format!("<!DOCTYPE html><title>Itself</title>{}<p>Words", meta("1"));
            let kind = "text/html\r\nRefresh: 1; url=/forward-itself";
            super::answer(kind, html.as_bytes())
        }
        "/forward-mail" => {
            let links = "<a href='javascript:go()'>Script</a><a href='data:text/html,x'>Data</a>";
            let meta = meta("0; url=mailto:someone@page.example");
            page("Mail", "/kept.css", &(meta + links))
        }
        _ => page("Local", "/kept.css", &meta("5; url=https://localhost/")),
    }
}

fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| {
        p.command(el, 0, Command::Navigate(to.into()))?;
        ask_toolbar(p, NOTICE)
    };
    let stayed_for = |p: &Probe, seconds| p.at.elapsed() > Duration::from_secs(seconds);
    let phase = p.phase;
    match phase {
        // Waiting only shows that nothing happens meanwhile.
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            go(p, BY_PAGE)?;
        }
        1 if stayed_for(p, 1) && notice_reads(p, "By page", TO_OTHER, "Go to")? => {
            expect("The page's forward was followed", asked("GET /new ") == 0)?;
            ask_toolbar(p, PRESS)?;
        }
        2 if is_shown(p.s()?, "https://other.example/new", "Elsewhere") => {
            expect("Not asked for once", asked("GET /new ") == 1)?;
            let list = own(p.s()?, |own| own.list_for_tests())?;
            let expected = [
                "rust-browser:test/start",
                BY_PAGE,
                "https://other.example/new",
            ];
            expect("It is no step of the list", list == expected)?;
            p.command(el, 0, Command::Back)?;
            ask_toolbar(p, NOTICE)?;
        }
        // Back to a page that forwards is not a way on.
        3 if stayed_for(p, 1) && notice_reads(p, "By page", TO_OTHER, "Go to")? => {
            expect("Back was forwarded again", asked("GET /new ") == 1)?;
            go(p, BY_HEADER)?;
        }
        4 => {
            let text = "This page wants to forward you to https://page.example/second.";
            if !stayed_for(p, 1) || !notice_reads(p, "By header", text, "Go to")? {
                return gave_up(p);
            }
            expect("The header was followed", asked("GET /second ") == 0)?;
            p.command(el, 0, Command::DismissNotice)?;
            ask_toolbar(p, NOTICE)?;
        }
        5 if notice_reads(p, "By header", "", "")? => {
            // Without its notice there is no way there either.
            p.command(el, 0, Command::FollowForward)?;
            go(p, ITSELF)?;
        }
        6 if stayed_for(p, 3) && notice_reads(p, "Itself", "", "")? => {
            expect("It went on", asked("GET /second ") == 0)?;
            expect("It was reloaded", asked("GET /forward-itself ") == 1)?;
            go(p, MAIL)?;
        }
        // Links to such addresses are not followed either, which a notice of their own says.
        7 if notice_reads(p, "Mail", NOWHERE, "")? => click_row(p.s()?, 0)?,
        8 | 9 if p.s()?.notice == own_place::NO_SUCH_LINKS => {
            let tab = p.s()?.tabs.active().map(|tab| tab.url.clone());
            expect("A link led somewhere", tab.as_deref() == Some(MAIL))?;
            p.command(el, 0, Command::DismissNotice)?;
            if phase == 8 {
                click_row(p.s()?, 1)?;
            } else {
                ask_toolbar(p, NOTICE)?;
            }
        }
        10 if notice_reads(p, "Mail", NOWHERE, "")? => go(p, LOCAL)?,
        11 => {
            let text = "This page wants to forward you to localhost.";
            if !notice_reads(p, "Local", text, "Go to")? {
                return gave_up(p);
            }
            ask_toolbar(p, PRESS)?;
        }
        // It is refused as a link there is, and Back leads to the page again.
        12 if own(p.s()?, |own| own.refused())? == Some(Refusal::NotPublic) => {
            ask_toolbar(p, INSTEAD_PAGE)?;
        }
        13 => {
            let to = "https://localhost/";
            if !refusal_page_reads(p, Refusal::NotPublic, to, "instead-title", 0)? {
                return gave_up(p);
            }
            p.command(el, 0, Command::Back)?;
        }
        14 if is_shown(p.s()?, LOCAL, "Local") => {
            expect("Another tab opened", p.s()?.tabs.items.len() == 2)?;
            p.log = vec!["own engine: pages that forward".into()];
            p.done = true;
            el.exit();
        }
        _ => return gave_up(p),
    }
    p.next();
    Ok(())
}

/// Seam 3 of pages that forward by themselves.
#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_asks_before_a_page_forwards() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-forwards", steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
