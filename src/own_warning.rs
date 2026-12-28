//! What an own-engine tab says in the notice bar beside its page: that some of the page is
//! missing, or that it wants to forward them, and what the person can do about it. All of it
//! is the browser's own text.
//!
//! What is missing is known in three places. The rules for real sites know how the page's
//! contents ended and why a file was not loaded, which no page process is told. The page
//! process knows which files the page needs, and what is wrong inside them. The server said
//! whether it refused the page. [`Partial`] puts them together and decides which one notice
//! shows.
use page_bridge::{
    host::{Change, FileId},
    message::{Notice, SheetProblem},
};
use request_rules::{End, Failure, Reason};
use rust_browser::own_place::{Place, WayOn};
use std::{borrow::Cow, collections::HashMap};

const TOO_LARGE: &str = "This page is too large for the own engine. Only its beginning is shown.";
const FILES_LEFT_OUT: &str =
    "This page has more files than the own engine loads. Some pictures or styles are missing.";
const BROKE_OFF: &str = "The connection broke off, so this page is incomplete.";
const STYLES_MISSING: &str = "Some of this page's styles could not be loaded.";
const FORWARDS_ELSEWHERE: &str =
    "This page wants to forward you to an address that the own engine cannot open.";
/// The most characters of an address in a notice.
const LONGEST_ADDRESS: usize = 200;

/// The statuses with which a server refuses who asks, not what is asked for: it wants a
/// login, forbids it, or takes no such browser or so many requests.
const REFUSALS: [u16; 4] = [401, 403, 406, 429];

/// What an own-engine tab says in the notice bar beside its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub text: Cow<'static, str>,
    /// The button beside it.
    pub way: Option<WayOn>,
}

/// What is missing from the page an own-engine tab shows and where that wants to forward to,
/// which it tells of until the tab moves to another page.
#[derive(Clone, Debug, Default)]
pub struct Partial {
    /// Only the page's beginning was read.
    only_beginning: bool,
    /// Its latest picture stopped at the drawing limit.
    drawing_cut_short: bool,
    /// Files are missing because the page has too many, or too much of them.
    files_left_out: bool,
    /// Its contents ended too early.
    broke_off: bool,
    /// Its contents were not all there when they ended, also because the person stopped them.
    ends_early: bool,
    /// Its site answered, and its contents have not ended yet. Never so for a test page.
    awaits_end: bool,
    /// The status with which its site refused it, and sent this page instead.
    refused_with: Option<u16>,
    /// What is wrong with the style sheets named at its top.
    sheet_too_large: bool,
    sheet_missing: bool,
    /// Why files were not loaded, by their numbers in the page, for when the page process says
    /// which of them count.
    reasons: HashMap<u32, Reason>,
    /// Where it would forward to by itself, as its server or the page process says.
    forwards_to: Option<String>,
    /// The notice about that was put away by hand.
    forward_dismissed: bool,
    /// The person stopped it: what never came for that is no news.
    stopped: bool,
    /// The warning was put away by hand.
    dismissed: bool,
}

impl Partial {
    /// The site answered with this status, and a header that forwards to this address.
    pub fn answered(&mut self, status: u16, forwards_to: Option<String>) {
        self.forwards_to = forwards_to;
        self.refused_with = REFUSALS.contains(&status).then_some(status);
        self.awaits_end = true;
    }

    /// The page's contents ended like this. Returns whether they broke off.
    pub fn ended(&mut self, end: End) -> bool {
        self.awaits_end = false;
        self.ends_early = end != End::Whole;
        match end {
            End::Whole | End::Incomplete(Failure::Ended) => {}
            End::TooLong => self.only_beginning = true,
            End::Incomplete(_) => self.broke_off = true,
        }
        self.broke_off
    }

    /// A file that the page asked for was not loaded.
    pub fn not_loaded(&mut self, file: u32, why: Reason) {
        self.files_left_out |= why == Reason::TooMuch;
        self.reasons.insert(file, why);
    }

    /// Takes what the page process says is missing from the page.
    pub fn hear(&mut self, change: &Change) {
        match change {
            Change::Notice(notice) => self.noticed(*notice),
            Change::StyleSheetMissing { file, problem } => {
                self.lacks_sheet(file.map(FileId::number), *problem);
            }
            // The first counts, and the server's comes before the page.
            Change::Forwards(address) => {
                self.forwards_to.get_or_insert_with(|| address.clone());
            }
            _ => {}
        }
    }

    /// The page process gave this notice. A broken structure stops the page instead, which
    /// the stopped page tells.
    fn noticed(&mut self, notice: Notice) {
        match notice {
            Notice::TooLarge => self.only_beginning = true,
            Notice::Incomplete => self.broke_off |= !self.stopped,
            Notice::FilesLeftOut => self.files_left_out = true,
            Notice::BrokenStructure => {}
        }
    }

    /// The page does without this style sheet, named at its top; there is no file if the
    /// browser was not asked for it.
    fn lacks_sheet(&mut self, file: Option<u32>, problem: SheetProblem) {
        let reason = file.and_then(|file| self.reasons.get(&file));
        match (problem, reason) {
            (SheetProblem::TooLarge, _) | (_, Some(Reason::TooLarge)) => {
                self.sheet_too_large = true;
            }
            // Another notice tells of these.
            (_, Some(Reason::TooMuch)) => {}
            (SheetProblem::Missing, Some(Reason::Failed(Failure::Ended))) => {}
            (SheetProblem::Missing, None) if self.stopped => {}
            _ => self.sheet_missing = true,
        }
    }

    /// The person stopped the page while it was loading, or went on to another.
    pub fn stop(&mut self) {
        self.stopped = true;
        // Nobody says how the contents of a page that was left ended.
        self.ends_early |= self.awaits_end;
    }

    /// A picture came, whole or cut short.
    pub fn drawn(&mut self, complete: bool) {
        self.drawing_cut_short = !complete;
    }

    /// The person put the notice away that [`Partial::warning`] gives. One about something
    /// else can follow it.
    pub fn dismiss(&mut self) {
        if self.forwards_to.is_some() && !self.forward_dismissed {
            self.forward_dismissed = true;
        } else {
            self.dismissed = true;
        }
    }

    /// Where the page at `page` wants to forward to, unless that notice was put away: by the
    /// rules for its links, because it is no more than one.
    pub fn forward(&self, page: &Place) -> Option<Result<Place, &'static str>> {
        let address = self.forwards_to.as_ref()?;
        (!self.forward_dismissed).then(|| page.linked(address))
    }

    pub fn broke_off(&self) -> bool {
        self.broke_off
    }

    /// Whether some of the page's text may be missing from what it shows.
    pub fn is_only_part(&self) -> bool {
        self.ends_early || self.broke_off || self.only_beginning || self.drawing_cut_short
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// The one notice for all of it, beside the page at `page`. No other engine can open a
    /// test page.
    pub fn warning(&self, page: &Place) -> Option<Warning> {
        // First, because the page may be there for nothing else.
        if let Some(to) = self.forward(page) {
            return Some(match to {
                Ok(to) => Warning {
                    text: format!("This page wants to forward you to {}.", name(&to, page)).into(),
                    way: Some(WayOn::GoTo),
                },
                Err(_) => Warning {
                    text: FORWARDS_ELSEWHERE.into(),
                    way: None,
                },
            });
        }
        if self.dismissed {
            return None;
        }
        let (text, way) = if self.only_beginning || self.drawing_cut_short {
            (TOO_LARGE.into(), WayOn::OpenInSystemEngine)
        } else if self.files_left_out {
            (FILES_LEFT_OUT.into(), WayOn::OpenInSystemEngine)
        } else if self.broke_off {
            (BROKE_OFF.into(), WayOn::TryAgain)
        } else if let Some(status) = self.refused_with {
            let text = format!(
                "This site refused the request ({status}). It may not accept the own engine."
            );
            (text.into(), WayOn::OpenInSystemEngine)
        } else if self.sheet_too_large {
            (STYLES_MISSING.into(), WayOn::OpenInSystemEngine)
        } else if self.sheet_missing {
            (STYLES_MISSING.into(), WayOn::TryAgain)
        } else {
            return None;
        };
        let is_test_page = matches!(page, Place::TestPage { .. });
        let leads_nowhere = is_test_page && way == WayOn::OpenInSystemEngine;
        Some(Warning {
            text,
            way: (!leads_nowhere).then_some(way),
        })
    }
}

/// How a notice beside the page at `page` calls another place: by its host, or if that is the
/// same by its address, as far as there is room.
fn name(to: &Place, page: &Place) -> String {
    let host = |place: &Place| match place {
        Place::Address(address) | Place::WithLogin(address) => Some(address.host().to_owned()),
        _ => None,
    };
    if let Some(name) = host(to).filter(|name| host(page).as_ref() != Some(name)) {
        return name;
    }
    let address = to.text();
    match address.char_indices().nth(LONGEST_ADDRESS) {
        Some((end, _)) => format!("{}…", &address[..end]),
        None => address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use request_rules::Refusal;
    use rust_browser::own_place::WayOn::{GoTo, OpenInSystemEngine, TryAgain};

    fn site() -> Place {
        Place::website("https://a.example/page?x").unwrap()
    }

    fn shown(partial: &Partial) -> Option<(String, WayOn)> {
        let warning = partial.warning(&site())?;
        Some((warning.text.into_owned(), warning.way.unwrap()))
    }

    fn told(text: &str, way: WayOn) -> Option<(String, WayOn)> {
        Some((text.to_owned(), way))
    }

    #[test]
    fn a_page_with_everything_has_no_notice() {
        let mut partial = Partial::default();
        partial.answered(200, None);
        partial.ended(End::Whole);
        partial.drawn(true);
        assert_eq!(partial.warning(&site()), None);
        // An error page of the site is a page like any other.
        for status in [400, 404, 410, 500, 503] {
            partial.answered(status, None);
            assert_eq!(partial.warning(&site()), None, "{status}");
        }
        // The stopped page tells of this.
        partial.noticed(Notice::BrokenStructure);
        assert_eq!(partial.warning(&site()), None);
    }

    #[test]
    fn only_the_first_of_several_notices_shows() {
        let mut partial = Partial::default();
        let sheet = |partial: &mut Partial, problem| partial.lacks_sheet(None, problem);
        // From the last in the order to the first.
        sheet(&mut partial, SheetProblem::Missing);
        assert_eq!(shown(&partial), told(STYLES_MISSING, TryAgain));
        sheet(&mut partial, SheetProblem::TooLarge);
        assert_eq!(shown(&partial), told(STYLES_MISSING, OpenInSystemEngine));
        partial.answered(403, None);
        let refused = "This site refused the request (403). It may not accept the own engine.";
        assert_eq!(shown(&partial), told(refused, OpenInSystemEngine));
        assert!(partial.ended(End::Incomplete(Failure::BrokeOff)));
        assert_eq!(shown(&partial), told(BROKE_OFF, TryAgain));
        partial.noticed(Notice::FilesLeftOut);
        assert_eq!(shown(&partial), told(FILES_LEFT_OUT, OpenInSystemEngine));
        partial.drawn(false);
        assert_eq!(shown(&partial), told(TOO_LARGE, OpenInSystemEngine));
        partial.drawn(true);
        assert_eq!(shown(&partial), told(FILES_LEFT_OUT, OpenInSystemEngine));
        for cut in [
            |partial: &mut Partial| {
                partial.ended(End::TooLong);
            },
            |partial: &mut Partial| partial.noticed(Notice::TooLarge),
        ] {
            let mut partial = partial.clone();
            cut(&mut partial);
            assert_eq!(shown(&partial), told(TOO_LARGE, OpenInSystemEngine));
            partial.dismiss();
            assert_eq!(partial.warning(&site()), None);
        }
    }

    fn forwards(address: &str) -> Change {
        Change::Forwards(address.to_owned())
    }

    #[test]
    fn a_forward_is_told_before_anything_missing_and_put_away_alone() {
        let mut partial = Partial::default();
        partial.noticed(Notice::TooLarge);
        partial.hear(&forwards("https://b.example/next"));
        let forward = "This page wants to forward you to b.example.";
        assert_eq!(shown(&partial), told(forward, GoTo));
        // The first one counts.
        partial.hear(&forwards("https://c.example/"));
        assert_eq!(shown(&partial), told(forward, GoTo));
        partial.dismiss();
        assert_eq!(partial.forward(&site()), None);
        assert_eq!(shown(&partial), told(TOO_LARGE, OpenInSystemEngine));
        partial.dismiss();
        assert_eq!(partial.warning(&site()), None);

        // The other way round, a new one is still told.
        let mut partial = Partial::default();
        partial.noticed(Notice::TooLarge);
        partial.dismiss();
        partial.hear(&forwards("https://b.example/next"));
        assert_eq!(shown(&partial), told(forward, GoTo));

        // The server's comes before the page's.
        let mut partial = Partial::default();
        partial.answered(200, Some("https://b.example/".to_owned()));
        partial.hear(&forwards("https://c.example/"));
        assert_eq!(shown(&partial), told(forward, GoTo));
    }

    #[test]
    fn a_forward_is_named_by_where_it_leads_and_judged_like_a_link() {
        let notice = |page: &Place, address: &str| {
            let mut partial = Partial::default();
            partial.hear(&forwards(address));
            partial.warning(page).unwrap()
        };
        let leads = |page: &Place, address: &str, name: &str| {
            let text = format!("This page wants to forward you to {name}.");
            let expected = Warning {
                text: text.into(),
                way: Some(GoTo),
            };
            assert_eq!(notice(page, address), expected);
        };
        let start = Place::test_page("start");
        leads(&site(), "http://b.example/x", "b.example");
        // What stands before an "@" is no host, and never shown.
        leads(&site(), "https://a.example@b.example/", "b.example");
        leads(
            &site(),
            "https://name:word@a.example/x",
            "https://a.example/x",
        );
        // The refusal page says why not.
        leads(&site(), "https://localhost/", "localhost");
        leads(&site(), "https://a.example/next", "https://a.example/next");
        let long = format!("https://a.example/{}", "x".repeat(300));
        leads(&site(), &long, &format!("{}…", &long[..200]));
        leads(&start, "https://a.example/next", "a.example");
        leads(&start, "rust-browser:test/boxes", "rust-browser:test/boxes");
        for (page, address) in [
            (site(), "mailto:x@b.example"),
            (site(), "javascript:go()"),
            (site(), "data:text/html,x"),
            (site(), "rust-browser:test/boxes"),
            (start, "rust-browser:new-tab"),
        ] {
            let nowhere = Warning {
                text: FORWARDS_ELSEWHERE.into(),
                way: None,
            };
            assert_eq!(notice(&page, address), nowhere, "{address}");
        }
    }

    #[test]
    fn a_test_page_is_never_offered_to_the_system_engine() {
        let mut partial = Partial::default();
        partial.lacks_sheet(None, SheetProblem::Missing);
        let ways = |partial: &Partial| partial.warning(&Place::test_page("start")).unwrap().way;
        assert_eq!(ways(&partial), Some(TryAgain));
        partial.noticed(Notice::TooLarge);
        assert_eq!(ways(&partial), None);
    }

    /// The page's process says that it lacks a style sheet, and the browser alone knows why.
    #[test]
    fn why_a_style_sheet_was_not_loaded_decides_what_helps() {
        let file = 1;
        let lacks = |why, problem| {
            let mut partial = Partial::default();
            partial.not_loaded(file, why);
            assert!(why == Reason::TooMuch || partial.warning(&site()).is_none());
            partial.lacks_sheet(Some(file), problem);
            shown(&partial)
        };
        let missing = SheetProblem::Missing;
        for why in [
            Reason::Failed(Failure::NoAnswer),
            Reason::Failed(Failure::ProcessEnded),
            Reason::Refused(Refusal::NotCss),
        ] {
            assert_eq!(lacks(why, missing), told(STYLES_MISSING, TryAgain));
        }
        let too_large = told(STYLES_MISSING, OpenInSystemEngine);
        assert_eq!(lacks(Reason::TooLarge, missing), too_large);
        let left_out = told(FILES_LEFT_OUT, OpenInSystemEngine);
        assert_eq!(lacks(Reason::TooMuch, missing), left_out);
        assert_eq!(lacks(Reason::Failed(Failure::Ended), missing), None);
    }

    #[test]
    fn what_never_came_because_the_person_stopped_is_no_news() {
        let mut partial = Partial::default();
        // A test page is always there as a whole.
        partial.stop();
        assert!(!partial.is_only_part());
        partial.answered(200, None);
        partial.stop();
        assert!(partial.is_only_part());
        assert!(!partial.ended(End::Incomplete(Failure::Ended)));
        assert!(partial.is_only_part());
        partial.noticed(Notice::Incomplete);
        partial.lacks_sheet(None, SheetProblem::Missing);
        assert_eq!(partial.warning(&site()), None);
        // What came is still too much, or damaged.
        partial.lacks_sheet(None, SheetProblem::Damaged);
        assert_eq!(shown(&partial), told(STYLES_MISSING, TryAgain));
    }
}
