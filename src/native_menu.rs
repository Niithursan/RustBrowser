//! "Open link in own engine" and "Open page in own engine" in WebView2's own right-click
//! menu of a website. The menu stays WebView2's: the browser only adds one item to it.
use crate::app::Event;
use rust_browser::{own_place::Place, tabs::TabId};
use std::{cell::Cell, rc::Rc};
use webview2_com::{
    ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler,
    Microsoft::Web::WebView2::Win32::*, take_pwstr,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR, Result};
use winit::event_loop::EventLoopProxy;
use wry::{WebView, WebViewExtWindows};

pub const OPEN_LINK: &str = "Open link in own engine";
pub const OPEN_PAGE: &str = "Open page in own engine";

/// What was right-clicked, as WebView2 says it.
struct Target {
    link: Option<String>,
    /// The address of the page in the tab, also for a click in a frame.
    page: String,
    /// Neither a link nor a picture, a video, marked text or a text field.
    is_page: bool,
}

/// An item for the menu.
struct Offer {
    label: &'static str,
    place: Place,
    /// WebView2's name of the item it goes below; it comes last where there is none.
    below: &'static str,
}

impl Target {
    /// What the menu gets for it: nothing where the own engine has no page to open, such as
    /// for a mail address.
    fn offer(&self) -> Option<Offer> {
        let (label, address, below) = match &self.link {
            Some(link) => (OPEN_LINK, link, "openLinkInNewWindow"),
            None if self.is_page => (OPEN_PAGE, &self.page, "print"),
            None => return None,
        };
        Some(Offer {
            label,
            place: Place::website(address)?,
            below,
        })
    }
}

/// Adds the item to every menu that opens in `view` while `is_offered`. Choosing it only
/// asks the browser, with [`Event::OpenInOwnEngine`].
pub fn install(
    view: &WebView,
    is_offered: Rc<Cell<bool>>,
    proxy: EventLoopProxy<Event>,
    tab: TabId,
) -> Result<()> {
    let environment: ICoreWebView2Environment9 = view.environment().cast()?;
    // SAFETY: registered against a live view on its UI thread, where the handler runs too.
    unsafe {
        let mut token = 0;
        view.webview()
            .cast::<ICoreWebView2_11>()?
            .add_ContextMenuRequested(
                &ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args.filter(|_| is_offered.get())
                        && let Some(offer) = target(&args)?.offer()
                    {
                        add(&environment, &args.MenuItems()?, offer, proxy.clone(), tab)?;
                    }
                    Ok(())
                })),
                &mut token,
            )
    }
}

fn target(args: &ICoreWebView2ContextMenuRequestedEventArgs) -> Result<Target> {
    let (mut has_link, mut is_editable) = (BOOL::default(), BOOL::default());
    let mut kind = COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND::default();
    let (mut link, mut page) = (PWSTR::null(), PWSTR::null());
    // SAFETY: reads properties of a live event argument into locals; `take_pwstr` frees the
    // texts, which are the caller's.
    unsafe {
        let target = args.ContextMenuTarget()?;
        target.Kind(&mut kind)?;
        target.IsEditable(&mut is_editable)?;
        target.HasLinkUri(&mut has_link)?;
        if has_link.as_bool() {
            target.LinkUri(&mut link)?;
        }
        target.PageUri(&mut page)?;
        Ok(Target {
            link: has_link.as_bool().then(|| take_pwstr(link)),
            page: take_pwstr(page),
            is_page: kind == COREWEBVIEW2_CONTEXT_MENU_TARGET_KIND_PAGE && !is_editable.as_bool(),
        })
    }
}

fn add(
    environment: &ICoreWebView2Environment9,
    items: &ICoreWebView2ContextMenuItemCollection,
    offer: Offer,
    proxy: EventLoopProxy<Event>,
    tab: TabId,
) -> Result<()> {
    let Offer {
        label,
        place,
        below,
    } = offer;
    // SAFETY: live objects of the menu that is about to open, on their UI thread.
    unsafe {
        let item = environment.CreateContextMenuItem(
            &HSTRING::from(label),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )?;
        let mut token = 0;
        item.add_CustomItemSelected(
            &CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                let _ = proxy.send_event(Event::OpenInOwnEngine(tab, place.clone()));
                Ok(())
            })),
            &mut token,
        )?;
        let mut count = 0;
        items.Count(&mut count)?;
        let mut at = count;
        for index in 0..count {
            let mut name = PWSTR::null();
            items.GetValueAtIndex(index)?.Name(&mut name)?;
            if take_pwstr(name) == below {
                at = index + 1;
                break;
            }
        }
        items.InsertValueAtIndex(at, &item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(link: Option<&str>, page: &str, is_page: bool) -> Option<(&'static str, String)> {
        let target = Target {
            link: link.map(str::to_owned),
            page: page.into(),
            is_page,
        };
        let offer = target.offer()?;
        Some((offer.label, offer.place.address()))
    }

    #[test]
    fn a_link_comes_before_the_page_and_only_websites_are_offered() {
        const PAGE: &str = "https://a.example/page";
        let link = |address| offered(Some(address), PAGE, true);
        let other = "http://b.example/x?y#z";
        assert_eq!(link(other), Some((OPEN_LINK, other.into())));
        assert_eq!(
            link("https://name:secret@b.example/"),
            Some((OPEN_LINK, "https://b.example/".into()))
        );
        for nowhere in ["mailto:a@b.example", "javascript:void(0)", "about:blank"] {
            assert_eq!(link(nowhere), None, "{nowhere}");
        }
        assert_eq!(offered(None, PAGE, true), Some((OPEN_PAGE, PAGE.into())));
        // Over a picture, marked text or a text field the menu is about that.
        assert_eq!(offered(None, PAGE, false), None);
        for own in ["about:blank", "chrome-extension://abc/options.html"] {
            assert_eq!(offered(None, own, true), None, "{own}");
        }
    }
}
