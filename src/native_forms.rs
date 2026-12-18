//! The Windows form helper's own script world (spike for #161).
//!
//! On Linux the form helper runs in a WebKit script world of its own
//! (`linux_forms`). WebView2 offers no such world through its COM interface, so
//! the browser asks the engine through the DevTools Protocol on the view itself:
//!
//! 1. `Runtime.bindingCalled` events are watched first, so no message is missed.
//! 2. `Page.enable` and `Runtime.enable`: measured on WebView2 (2026-12-18),
//!    without `Page.enable` the script never runs, and without `Runtime.enable`
//!    the binding is missing from contexts made after it was added.
//! 3. `Runtime.addBinding` gives a function named [`BINDING`] only to execution
//!    contexts named [`WORLD`] (`executionContextName`), in every later document.
//! 4. `Page.addScriptToEvaluateOnNewDocument` runs the helper in a world named
//!    [`WORLD`] (`worldName`) at the start of every new document.
//!
//! Page scripts run in the page's main world: they cannot see the helper's
//! globals or the binding, so they cannot call it and cannot make the browser
//! receive a message. With `Runtime.enable` the engine builds previews of what
//! pages log; the native test checks that a page logging an object with a
//! getter (a known way to notice a DevTools client) does not have it called.
//!
//! What this does not decide yet, and the login store (#163) must: the event
//! names an execution context by number only, so a message from a frame cannot be
//! told from one from the top document here. The helper only reports from the top
//! document, and the browser must also check the origin a message names against
//! the view's own.
//!
//! Only the native test uses this module until #163 puts the helper into
//! website views.
use crate::native_shield::parameters;
use std::{collections::VecDeque, rc::Rc};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::core::HSTRING;
use wry::{WebView, WebViewExtWindows};

/// The helper's script world, as on Linux.
pub const WORLD: &str = "rust-browser-forms";
/// The function the helper calls to reach the browser, only in [`WORLD`].
pub const BINDING: &str = "rustBrowserForms";
/// The longest message the helper may send, as on Linux.
pub const MAX_MESSAGE: usize = 16 * 1024;

/// What the browser hears from the helper's world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Helper {
    /// The binding and the script are registered with the engine.
    Registered,
    /// The engine refused a registration step; nothing must fall back to the
    /// page's own world.
    Refused(String),
    /// A message the helper sent, within [`MAX_MESSAGE`].
    Message(String),
}

/// The binding's message in a `Runtime.bindingCalled` event, if it is the
/// helper's and within [`MAX_MESSAGE`].
fn message(parameters: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Called {
        name: String,
        payload: String,
    }
    // A bounded event: one far past the limit is dropped before it is parsed.
    // Escaping makes a payload at most six times longer (`\u0000`).
    if parameters.len() > 6 * MAX_MESSAGE + 1024 {
        return None;
    }
    let called: Called = serde_json::from_str(parameters).ok()?;
    (called.name == BINDING && called.payload.len() <= MAX_MESSAGE).then_some(called.payload)
}

/// Runs `script` in [`WORLD`] in every new document of `view`, and gives `hear`
/// what it sends through the binding. Registration ends with
/// [`Helper::Registered`], or with [`Helper::Refused`] at the first step the
/// engine refuses, after which no further step is sent.
pub fn isolate(
    view: &WebView,
    script: &str,
    hear: impl Fn(Helper) + 'static,
) -> windows::core::Result<()> {
    let hear: Rc<dyn Fn(Helper)> = Rc::new(hear);
    let core = view.webview();
    // Not removed yet: #163 must remove it with the view's other handlers.
    let mut token = 0;
    let heard = hear.clone();
    // SAFETY: registration on this live view in its UI apartment; the handler
    // keeps only the callback and reads only the arguments it is handed.
    unsafe {
        core.GetDevToolsProtocolEventReceiver(&HSTRING::from("Runtime.bindingCalled"))?
            .add_DevToolsProtocolEventReceived(
                &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args
                        // `parameters` reads the live arguments of the event
                        // being handled.
                        && let Some(text) = message(&parameters(&args))
                    {
                        heard(Helper::Message(text));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
    }
    let steps = VecDeque::from([
        ("Page.enable", "{}".to_string()),
        ("Runtime.enable", "{}".to_string()),
        (
            "Runtime.addBinding",
            serde_json::json!({ "name": BINDING, "executionContextName": WORLD }).to_string(),
        ),
        (
            "Page.addScriptToEvaluateOnNewDocument",
            serde_json::json!({ "source": script, "worldName": WORLD }).to_string(),
        ),
    ]);
    register(core, steps, hear);
    Ok(())
}

/// Sends the first of `steps`, and each next one only once the engine accepted
/// the one before, so the binding exists before the script is registered.
fn register(
    core: ICoreWebView2,
    mut steps: VecDeque<(&'static str, String)>,
    hear: Rc<dyn Fn(Helper)>,
) {
    let Some((method, parameters)) = steps.pop_front() else {
        hear(Helper::Registered);
        return;
    };
    let (next, heard) = (core.clone(), hear.clone());
    let mut done = Some(move |result: windows::core::Result<()>| match result {
        Ok(()) => register(next, steps, heard),
        Err(error) => heard(Helper::Refused(format!("{method}: {error}"))),
    });
    // SAFETY: a DevTools call on this live view in its UI apartment; the handler
    // owns its continuation and runs it once.
    let sent = unsafe {
        core.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
                if let Some(done) = done.take() {
                    done(result);
                }
                Ok(())
            })),
        )
    };
    if let Err(error) = sent {
        hear(Helper::Refused(format!("{method}: {error}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_helpers_binding_within_the_limit_is_heard() {
        assert_eq!(
            message(r#"{"name":"rustBrowserForms","payload":"{}","executionContextId":3}"#),
            Some("{}".into())
        );
        // Another binding, a payload past the limit, or a malformed event.
        assert_eq!(
            message(r#"{"name":"other","payload":"{}","executionContextId":3}"#),
            None
        );
        let long = serde_json::json!({
            "name": BINDING,
            "payload": "x".repeat(MAX_MESSAGE + 1),
            "executionContextId": 3
        });
        assert_eq!(message(&long.to_string()), None);
        let longest = serde_json::json!({
            "name": BINDING,
            "payload": "x".repeat(MAX_MESSAGE),
            "executionContextId": 3
        });
        assert_eq!(message(&longest.to_string()), Some("x".repeat(MAX_MESSAGE)));
        assert_eq!(message(r#"{"name":"rustBrowserForms"}"#), None);
        assert_eq!(message("not json"), None);
    }
}
