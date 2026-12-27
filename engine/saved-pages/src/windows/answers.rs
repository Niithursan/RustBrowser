//! Asks the system engine what the reading tasks give on a saved page.

use super::browser::{Browser, LOADING, Result, Use};
use super::parts;
use super::record::{answer_from, engine_version, settle};
use crate::answers::{
    Answers, Copied, Found, Landing, Paragraph, START, Section, Word, first_shown,
    paragraphs_to_copy, scroll_to, section_links, words_to_find,
};
use crate::folder::Folder;
use crate::recording::{Layout, Place, Recording, View};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::time::Duration;

/// Goes to a part of the page, and gives how far down the window is then, the furthest it
/// can be, the number of the first text from the part on, if there is a part, and whether
/// that is in a closed `<details>`. Texts are numbered as in `layout.js`. `null` if it did
/// not go.
const GO: &str = r"((address, start) => {
  const view = document.scrollingElement;
  view.scrollTo({ left: 0, top: start, behavior: 'instant' });
  const name = address.slice(address.indexOf('#') + 1);
  // Going there opens it.
  const closed = new Set(document.querySelectorAll('details:not([open])'));
  if (name) location.hash = name; else location.href = address;
  if (location.href !== address) return null;
  const from = document.querySelector(':target');
  const unread = new Set(['SCRIPT', 'STYLE', 'TEMPLATE', 'TEXTAREA', 'OPTION', 'TITLE']);
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let text = 0;
  while (from && walker.nextNode()) {
    const [node, element] = [walker.currentNode, walker.currentNode.parentElement];
    if (!element || unread.has(element.tagName) || !/[^ \t\n\r\f]/.test(node.data)) continue;
    if (!(from.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_PRECEDING)) break;
    text += 1;
  }
  return [scrollY, view.scrollHeight - view.clientHeight, from && text,
    [...closed].filter((one) => one.open && !(one.open = false)).length > 0];
})";

/// Chromium ignores more than 200 of these in 10 seconds.
const MOST_JUMPS: usize = 190;
const JUMPS_PAUSE: Duration = Duration::from_secs(11);

/// Counts how often words are found from the top of the page on.
const COUNT: &str = r"((words) => {
  getSelection().collapse(document.body, 0);
  let count = 0;
  while (count < 20000 && find(words)) count += 1;
  getSelection().empty();
  return count;
})";

/// How far down the page the first word of this text is, if it shows.
const TOP: &str = r"((number) => {
  const unread = new Set(['SCRIPT', 'STYLE', 'TEMPLATE', 'TEXTAREA', 'OPTION', 'TITLE']);
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let text = 0;
  while (walker.nextNode()) {
    const [node, element] = [walker.currentNode, walker.currentNode.parentElement];
    if (!element || unread.has(element.tagName) || !/[^ \t\n\r\f]/.test(node.data)) continue;
    if (text++ < number) continue;
    const word = node.data.match(/[^ \t\n\r\f]+/);
    const range = document.createRange();
    range.setStart(node, word.index);
    range.setEnd(node, word.index + word[0].length);
    const rect = range.getClientRects()[0];
    return rect && rect.height > 0 ? rect.y + scrollY : null;
  }
  return null;
})";

const OPEN: &str = "for (const one of document.querySelectorAll('details')) one.open = true";
const STEADY: &str = "* { scroll-behavior: auto !important }";
const ALL_CAN_BE_MARKED: &str = "* { user-select: text !important }";

/// A point on a word that can be dragged once all is marked: not in a link or a button.
const ANY_WORD: &str = r"(() => {
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  while (walker.nextNode()) {
    const [node, element] = [walker.currentNode, walker.currentNode.parentElement];
    if (element.closest('a, button, label, summary, select, textarea, script, style')) continue;
    // Asking for the style of what is in there would load its pictures.
    if (element.closest('details:not([open])')) continue;
    if (getComputedStyle(element).userSelect === 'none') continue;
    const found = node.data.match(/\w{4,}/);
    if (!found || !element.checkVisibility({ visibilityProperty: true })) continue;
    range.setStart(node, found.index);
    range.setEnd(node, found.index + found[0].length);
    const y = range.getBoundingClientRect().y + scrollY;
    scrollTo({ left: 0, top: Math.max(0, y - innerHeight / 3), behavior: 'instant' });
    const rect = range.getClientRects()[0];
    const at = [rect.x + rect.width / 2, rect.y + rect.height / 2];
    if (document.elementFromPoint(...at) === element) return at;
  }
  return null;
})()";

fn ask<T: DeserializeOwned>(browser: &mut Browser, script: &str) -> Result<T> {
    let answer = browser.ask(script)?;
    serde_json::from_str(&answer).map_err(|e| format!("a script of ours failed: {e}"))
}

fn add_style(browser: &mut Browser, style: &str) -> Result<()> {
    let script = format!(
        "(() => {{ const sheet = new CSSStyleSheet(); sheet.replaceSync({}); \
         document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]; }})()",
        json!(style)
    );
    browser.ask(&script).map(drop)
}

/// What the system engine answers for the page, whose layout has been recorded.
pub fn answer(folder: &Folder) -> Result<Answers> {
    answer_in(&mut Browser::open(Use::Program)?, folder)
}

/// The same in a view that is there already, as a process can have only one.
pub fn answer_in(browser: &mut Browser, folder: &Folder) -> Result<Answers> {
    let layout = folder.read::<Recording>(&View::WIDE.file())?.layout;
    browser.without_cache()?;
    let unknown = answer_from(browser, folder)?;
    let address = folder.page()?.address;
    browser.set_view(View::WIDE)?;
    open(browser, &address)?;
    let paragraphs = paragraphs(browser, &layout)?;
    let mut sections = sections(browser, &layout, &address)?;
    unknown.none().map_err(|e| format!("{address}: {e}"))?;

    // Again, as what is `:target` can look different. From here on the page may ask for what
    // a closed `<details>` has and nobody saved, which changes nothing of the text.
    browser.load("about:blank", LOADING)?;
    open(browser, &address)?;
    let closed_details: usize = ask(
        browser,
        "document.querySelectorAll('details:not([open])').length",
    )?;
    let whole = whole(browser)?;
    // This opens those in which it finds something.
    let found_as_shown = counts(browser, &layout)?;
    browser.ask(OPEN)?;
    let opened = match closed_details {
        0 => None,
        _ => Some(self::whole(browser)?),
    };
    for section in sections.iter_mut().filter(|section| section.in_closed) {
        section.to = opened_section(browser, &section.address)?;
    }
    add_style(browser, ALL_CAN_BE_MARKED)?;
    let of_all = counts(browser, &layout)?;
    let found = words_to_find(&layout)
        .into_iter()
        .zip(found_as_shown.into_iter().zip(of_all));
    Ok(Answers {
        engine: engine_version()?,
        page: folder.checksum()?,
        closed_details,
        sections,
        found: found
            .map(|(words, (count, of_all))| Found {
                words,
                count,
                of_all,
            })
            .collect(),
        whole: Copied {
            text: whole,
            opened,
        },
        paragraphs,
    })
}

/// Opens the page, whose own scrolling may not take time.
fn open(browser: &mut Browser, address: &str) -> Result<()> {
    browser.load(address, LOADING)?;
    settle(browser, address)?;
    add_style(browser, STEADY)
}

fn counts(browser: &mut Browser, layout: &Layout) -> Result<Vec<usize>> {
    let words = words_to_find(layout).into_iter();
    words
        .map(|words| ask(browser, &format!("{COUNT}({})", json!(words))))
        .collect()
}

fn whole(browser: &mut Browser) -> Result<String> {
    let at: Option<[f64; 2]> = ask(browser, ANY_WORD)?;
    let at = at.ok_or("the page has no text that could be marked")?;
    browser.ask("document.execCommand('selectAll')")?;
    browser
        .marked_text(at)
        .map_err(|e| format!("all, at {at:?}: {e}"))
}

fn paragraphs(browser: &mut Browser, layout: &Layout) -> Result<Vec<Paragraph>> {
    let mut paragraphs = Vec::new();
    for at in paragraphs_to_copy(layout) {
        let place = layout.texts[at.text].words[at.word].1;
        let place = place.ok_or("a word that shows has no place")?;
        let top = scroll_to(&place, layout.area[1]);
        let script = format!("getSelection().empty(); scrollTo(0, {top}); scrollY");
        // The page can end before that.
        let top: f64 = ask(browser, &script)?;
        let [x, y, width, height] = place.at;
        let point = [x + width / 2.0, y + height / 2.0 - top];
        let script = format!("!!document.elementFromPoint(...{point:?})?.closest('summary')");
        if ask(browser, &script)? {
            paragraphs.push(Paragraph { at, text: None });
            continue;
        }
        browser.click(point, 3)?;
        paragraphs.push(Paragraph {
            at,
            text: Some(
                browser
                    .marked_text(point)
                    .map_err(|e| format!("{at:?}: {e}"))?,
            ),
        });
    }
    Ok(paragraphs)
}

fn sections(browser: &mut Browser, layout: &Layout, address: &str) -> Result<Vec<Section>> {
    browser.ask("getSelection().empty()")?;
    let mut sections = Vec::new();
    for (number, address) in section_links(layout, address).into_iter().enumerate() {
        if number > 0 && number % MOST_JUMPS == 0 {
            std::thread::sleep(JUMPS_PAUSE);
        }
        let (scroll, furthest, text, in_closed) = go(browser, &address)?;
        let start = START.min(furthest);
        let to = match text {
            Some(text) => {
                let (at, place) = shown_from(layout, text).ok_or("a link leads past all text")?;
                Landing::Word {
                    at,
                    below: round(place.at[1] - scroll),
                    at_end: scroll >= furthest - 1.0,
                }
            }
            None if scroll == 0.0 => Landing::Top,
            None if (scroll - start).abs() < 1.0 => Landing::Nowhere,
            None => return Err("a link leads to a part without a word".to_owned()),
        };
        sections.push(Section {
            address,
            to,
            in_closed,
        });
    }
    Ok(sections)
}

/// See [`GO`].
fn go(browser: &mut Browser, address: &str) -> Result<(f64, f64, Option<usize>, bool)> {
    let went: Option<_> = ask(browser, &format!("{GO}({}, {START})", json!(address)))?;
    went.ok_or_else(|| "the system engine did not follow a link".to_owned())
}

/// Where a link to a part leads that was in a closed `<details>`, with all of them open.
fn opened_section(browser: &mut Browser, address: &str) -> Result<Landing> {
    browser.ask("getSelection().empty()")?;
    let (scroll, furthest, text, _) = go(browser, address)?;
    let text = text.ok_or("a part of the page is gone")?;
    let top: Option<f64> = ask(browser, &format!("{TOP}({text})"))?;
    let top = top.ok_or("a link leads to a word that does not show")?;
    Ok(Landing::Word {
        at: Word { text, word: 0 },
        below: round(top - scroll),
        at_end: scroll >= furthest - 1.0,
    })
}

fn round(number: f64) -> f64 {
    (number * 100.0).round() / 100.0
}

/// The first word that shows from this text on.
fn shown_from(layout: &Layout, from: usize) -> Option<(Word, Place)> {
    let texts = layout.texts.iter().enumerate().skip(from);
    let mut words = texts.filter_map(|(text, words)| Some((text, words, first_shown(words)?)));
    let (text, words, word) = words.next()?;
    Some((Word { text, word }, words.words[word].1?))
}

/// Asks about these pages, several at once.
pub fn answer_each(folders: &[Folder]) -> Vec<Result<Answers>> {
    parts::each(folders, 4, |folder| {
        parts::start("answers-run", folder, &[])
    })
}
