//! Saved passwords and form filling on Linux: the shared form helper
//! (`rust_browser::forms`) in a WebKit script world of its own, and the fill
//! calls into it.
use gtk::glib;
use javascriptcore::ValueExt;
use rust_browser::forms::{CHANNEL, SCRIPT, WORLD, read};
pub use rust_browser::forms::{Message, merge_contact, origin};
use webkit2gtk::gio;
use webkit2gtk::{
    UserContentInjectedFrames, UserContentManagerExt, UserScript, UserScriptInjectionTime,
    WebViewExt,
};

/// Install the helper in a website view and pass its messages, from that view
/// only, to `message`.
pub fn install(view: &webkit2gtk::WebView, message: impl Fn(Message) + 'static) {
    let Some(manager) = view.user_content_manager() else {
        return;
    };
    if !manager.register_script_message_handler_in_world(CHANNEL, WORLD) {
        return;
    }
    manager.add_script(&UserScript::for_world(
        SCRIPT,
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::End,
        WORLD,
        &[],
        &[],
    ));
    let page = view.clone();
    manager.connect_script_message_received(Some(CHANNEL), move |_, result| {
        let Some(body) = result.js_value().map(|value| value.to_str().to_string()) else {
            return;
        };
        // Only a message about the page the view shows now.
        let shown = page.uri().and_then(|uri| origin(&uri));
        if let Some(found) = read(&body)
            && shown.as_deref() == Some(found.origin())
        {
            message(found);
        }
    });
}

/// Call one of the helper's fill functions with `arguments`.
fn call(view: &webkit2gtk::WebView, body: &str, arguments: &[(&str, &str)]) {
    let dict = glib::VariantDict::new(None);
    for (name, value) in arguments {
        dict.insert(name, value);
    }
    view.call_async_javascript_function(
        body,
        Some(&dict.end()),
        Some(WORLD),
        None,
        gio::Cancellable::NONE,
        |_| {},
    );
}

/// Fill the page's login form with a saved login.
pub fn fill_login(view: &webkit2gtk::WebView, username: &str, password: &str) {
    call(
        view,
        "return window.rustBrowserFillLogin(username, password);",
        &[("username", username), ("password", password)],
    );
}

/// Fill the page's empty contact fields with saved details (JSON).
pub fn fill_contact(view: &webkit2gtk::WebView, json: &str) {
    call(
        view,
        "return window.rustBrowserFillContact(values);",
        &[("values", json)],
    );
}
