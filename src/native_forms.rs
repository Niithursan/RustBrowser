//! The form helper on Windows, in a script world of its own.
//!
//! On Linux the form helper runs in a WebKit script world of its own
//! (`linux_forms`). WebView2 offers no such world through its COM interface, so
//! the browser asks the engine through the DevTools Protocol on the view itself:
//!
//! 1. Events are watched first, so none is missed: `Runtime.bindingCalled`
//!    (the helper's messages) and the execution contexts made and dropped.
//! 2. `Page.enable` and `Runtime.enable`: measured on WebView2 (2026-12-18),
//!    without `Page.enable` the script never runs, and without `Runtime.enable`
//!    the binding is missing from contexts made after it was added.
//! 3. `Runtime.addBinding` gives a function named [`CHANNEL`] only to execution
//!    contexts named [`WORLD`] (`executionContextName`), in every later document.
//! 4. `Page.addScriptToEvaluateOnNewDocument` runs the helper in a world named
//!    [`WORLD`] (`worldName`) at the start of every new document.
//!
//! Page scripts run in the page's main world: they cannot see the helper's
//! globals or the binding, so they cannot call it and cannot make the browser
//! receive a message. Pages cannot make a world of their own, so every context
//! named [`WORLD`] is the helper's. The browser keeps their numbers
//! ([`Worlds`]) and takes a message only from one of them, and fills only into
//! one of them: a number the engine has since given to another context, such as
//! the page's own, is never used, so a password can never reach a page script.
//!
//! A message names its context by number only, not its frame. The helper
//! reports only from the top document (`forms.js`), and the browser also checks
//! the origin a message names against the view's own.
use crate::native_shield::parameters;
use rust_browser::forms::{CHANNEL, MAX_MESSAGE, WORLD};
use std::{cell::RefCell, collections::BTreeMap, collections::VecDeque, rc::Rc};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::core::HSTRING;
use wry::{WebView, WebViewExtWindows};

/// What the browser hears from the helper's world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Helper {
    /// The binding and the script are registered with the engine.
    Registered,
    /// The engine refused a registration step; nothing must fall back to the
    /// page's own world.
    Refused(String),
    /// A message the helper sent from its world `context`, within
    /// [`MAX_MESSAGE`].
    Message { context: i64, text: String },
}

/// The execution contexts of a view that are the helper's world in its top
/// frame, live now, and whether the helper's registration has finished.
#[derive(Default)]
pub struct Worlds {
    /// Live contexts named [`WORLD`], with the frame each belongs to.
    live: RefCell<BTreeMap<i64, String>>,
    /// The view's top frame, as its last top-level navigation named it.
    top: RefCell<Option<String>>,
    settled: std::cell::Cell<bool>,
}

impl Worlds {
    /// Whether the engine accepted or refused every registration step. Until
    /// then a new document might start without the helper.
    pub fn settled(&self) -> bool {
        self.settled.get()
    }

    /// Whether `context` is one of the helper's worlds in the top frame, live
    /// now. The script stays out of frames too; this does not rely on it.
    pub fn contains(&self, context: i64) -> bool {
        let top = self.top.borrow();
        self.live
            .borrow()
            .get(&context)
            .is_some_and(|frame| top.as_deref() == Some(frame.as_str()))
    }

    /// Follow a context event (`Runtime.executionContextCreated`,
    /// `...Destroyed` or `...sCleared`) or a navigation (`Page.frameNavigated`).
    fn follow(&self, event: &str, parameters: &str) {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Aux {
            frame_id: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Context {
            id: i64,
            name: String,
            aux_data: Aux,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Frame {
            id: String,
            parent_id: Option<String>,
        }
        #[derive(serde::Deserialize)]
        struct Navigated {
            frame: Frame,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Created {
            context: Context,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Destroyed {
            execution_context_id: i64,
        }
        if event == "Page.frameNavigated" {
            if let Ok(navigated) = serde_json::from_str::<Navigated>(parameters)
                && navigated.frame.parent_id.is_none()
            {
                *self.top.borrow_mut() = Some(navigated.frame.id);
            }
            return;
        }
        let mut worlds = self.live.borrow_mut();
        match event {
            "Runtime.executionContextCreated" => {
                if let Ok(created) = serde_json::from_str::<Created>(parameters)
                    && created.context.name == WORLD
                {
                    worlds.insert(created.context.id, created.context.aux_data.frame_id);
                }
            }
            "Runtime.executionContextDestroyed" => {
                if let Ok(destroyed) = serde_json::from_str::<Destroyed>(parameters) {
                    worlds.remove(&destroyed.execution_context_id);
                }
            }
            _ => worlds.clear(),
        }
    }
}

/// The binding's message in a `Runtime.bindingCalled` event, with its context,
/// if it is the helper's and within [`MAX_MESSAGE`].
fn message(parameters: &str) -> Option<(i64, String)> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Called {
        name: String,
        payload: String,
        execution_context_id: i64,
    }
    // A bounded event: one far past the limit is dropped before it is parsed.
    // Escaping makes a payload at most six times longer (`\u0000`).
    if parameters.len() > 6 * MAX_MESSAGE + 1024 {
        return None;
    }
    let called: Called = serde_json::from_str(parameters).ok()?;
    (called.name == CHANNEL && called.payload.len() <= MAX_MESSAGE)
        .then_some((called.execution_context_id, called.payload))
}

/// Runs `script` in [`WORLD`] in every new document of `view`, and gives `hear`
/// what it sends through the binding from a live helper world. Registration
/// ends with [`Helper::Registered`], or with [`Helper::Refused`] at the first
/// step the engine refuses, after which no further step is sent. The handlers
/// live as long as the view.
pub fn isolate(
    view: &WebView,
    script: &str,
    hear: impl Fn(Helper) + 'static,
) -> windows::core::Result<Rc<Worlds>> {
    let hear: Rc<dyn Fn(Helper)> = Rc::new(hear);
    let worlds = Rc::new(Worlds::default());
    let core = view.webview();
    let mut token = 0;
    for event in [
        "Runtime.executionContextCreated",
        "Runtime.executionContextDestroyed",
        "Runtime.executionContextsCleared",
        "Page.frameNavigated",
    ] {
        let followed = worlds.clone();
        // SAFETY: registration on this live view in its UI apartment; the
        // handler keeps only the shared set and reads only its arguments.
        unsafe {
            core.GetDevToolsProtocolEventReceiver(&HSTRING::from(event))?
                .add_DevToolsProtocolEventReceived(
                    &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            // `parameters` reads the live arguments of the
                            // event being handled.
                            followed.follow(event, &parameters(&args));
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
        }
    }
    let (heard, known) = (hear.clone(), worlds.clone());
    // SAFETY: as above; the handler keeps only the callback and the set.
    unsafe {
        core.GetDevToolsProtocolEventReceiver(&HSTRING::from("Runtime.bindingCalled"))?
            .add_DevToolsProtocolEventReceived(
                &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args
                        // `parameters` reads the live arguments of the event
                        // being handled.
                        && let Some((context, text)) = message(&parameters(&args))
                        && known.contains(context)
                    {
                        heard(Helper::Message { context, text });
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
            serde_json::json!({ "name": CHANNEL, "executionContextName": WORLD }).to_string(),
        ),
        (
            "Page.addScriptToEvaluateOnNewDocument",
            serde_json::json!({ "source": script, "worldName": WORLD }).to_string(),
        ),
    ]);
    let settled = worlds.clone();
    register(
        core,
        steps,
        Rc::new(move |heard: Helper| {
            if matches!(heard, Helper::Registered | Helper::Refused(_)) {
                settled.settled.set(true);
            }
            hear(heard);
        }),
    );
    Ok(worlds)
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
    call(&core, method, &parameters, move |result| match result {
        Ok(()) => register(next, steps, heard),
        Err(error) => heard(Helper::Refused(format!("{method}: {error}"))),
    });
}

/// Calls DevTools `method` on `core`; `done` runs once with whether the
/// engine accepted it, also when the call could not be sent.
fn call(
    core: &ICoreWebView2,
    method: &str,
    parameters: &str,
    done: impl FnOnce(windows::core::Result<()>) + 'static,
) {
    let done = Rc::new(RefCell::new(Some(done)));
    let answered = done.clone();
    // SAFETY: a DevTools call on this live view in its UI apartment; the
    // handler owns its share of the continuation and runs it at most once.
    let sent = unsafe {
        core.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
                if let Some(done) = answered.borrow_mut().take() {
                    done(result);
                }
                Ok(())
            })),
        )
    };
    if let Err(error) = sent
        && let Some(done) = done.borrow_mut().take()
    {
        done(Err(error));
    }
}

/// Fill the login form of the helper's world `context` in `view`, if it is one
/// of the helper's live worlds. The username and password go as call
/// arguments, never as script text.
pub fn fill_login(
    view: &WebView,
    worlds: &Worlds,
    context: i64,
    username: &str,
    password: &str,
) -> Result<(), String> {
    if !worlds.contains(context) {
        return Err("This page changed; open the key button again.".into());
    }
    let parameters = serde_json::json!({
        "functionDeclaration": "function(username, password) { return window.rustBrowserFillLogin(username, password); }",
        "executionContextId": context,
        "arguments": [{ "value": username }, { "value": password }],
        "returnByValue": true,
        "silent": true,
    });
    call(
        &view.webview(),
        "Runtime.callFunctionOn",
        &parameters.to_string(),
        |_| {},
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_helpers_binding_within_the_limit_is_heard() {
        assert_eq!(
            message(r#"{"name":"rustBrowserForms","payload":"{}","executionContextId":3}"#),
            Some((3, "{}".into()))
        );
        // Another binding, a payload past the limit, or a malformed event.
        assert_eq!(
            message(r#"{"name":"other","payload":"{}","executionContextId":3}"#),
            None
        );
        let long = serde_json::json!({
            "name": CHANNEL,
            "payload": "x".repeat(MAX_MESSAGE + 1),
            "executionContextId": 3
        });
        assert_eq!(message(&long.to_string()), None);
        let longest = serde_json::json!({
            "name": CHANNEL,
            "payload": "x".repeat(MAX_MESSAGE),
            "executionContextId": 3
        });
        assert_eq!(
            message(&longest.to_string()),
            Some((3, "x".repeat(MAX_MESSAGE)))
        );
        assert_eq!(
            message(r#"{"name":"rustBrowserForms","payload":"{}"}"#),
            None
        );
        assert_eq!(message("not json"), None);
    }

    #[test]
    fn only_live_contexts_named_for_the_helper_are_its_worlds() {
        let worlds = Worlds::default();
        let created = |id: i64, name: &str, frame: &str| {
            serde_json::json!({
                "context": { "id": id, "name": name, "origin": "https://a.test",
                    "uniqueId": "x", "auxData": { "isDefault": name.is_empty(), "frameId": frame } }
            })
            .to_string()
        };
        let navigated = |frame: &str, parent: Option<&str>| {
            serde_json::json!({ "frame": { "id": frame, "parentId": parent, "loaderId": "l",
                "url": "https://a.test/", "securityOrigin": "https://a.test",
                "mimeType": "text/html" } })
            .to_string()
        };
        worlds.follow("Page.frameNavigated", &navigated("top", None));
        worlds.follow("Page.frameNavigated", &navigated("child", Some("top")));
        worlds.follow("Runtime.executionContextCreated", &created(1, "", "top"));
        worlds.follow("Runtime.executionContextCreated", &created(2, WORLD, "top"));
        worlds.follow(
            "Runtime.executionContextCreated",
            &created(3, "other", "top"),
        );
        worlds.follow("Runtime.executionContextCreated", &created(4, WORLD, "top"));
        assert!(!worlds.contains(1) && worlds.contains(2));
        assert!(!worlds.contains(3) && worlds.contains(4));
        // The helper's world in a frame is never one of its worlds, even if
        // the script ran there.
        worlds.follow(
            "Runtime.executionContextCreated",
            &created(5, WORLD, "child"),
        );
        assert!(!worlds.contains(5));
        worlds.follow(
            "Runtime.executionContextDestroyed",
            r#"{"executionContextId":2,"executionContextUniqueId":"x"}"#,
        );
        assert!(!worlds.contains(2) && worlds.contains(4));
        worlds.follow("Runtime.executionContextsCleared", "{}");
        assert!(!worlds.contains(4));
        // The page's own world, made later with a number the helper once had,
        // is not the helper's.
        worlds.follow("Runtime.executionContextCreated", &created(4, "", "top"));
        assert!(!worlds.contains(4));
        // Before any top-level navigation is known, nothing counts.
        let fresh = Worlds::default();
        fresh.follow("Runtime.executionContextCreated", &created(6, WORLD, "top"));
        assert!(!fresh.contains(6));
    }
}
