//! The form helper both platforms run (`forms.js`) and what the browser
//! accepts from it: its message format and the checks every message passes.
//!
//! The helper runs in its own script world in the top frame of normal
//! website views: on Linux a WebKit script world (`linux_forms`), on Windows a
//! world the DevTools Protocol makes (`native_forms`). Page scripts run in
//! another world: they cannot see the helper, call its fill functions or send
//! its messages, so a page cannot invent a login to save or read one that is
//! filled. Every message is bounded and checked, and its origin must be the
//! view's own. Filling happens only when the user chooses it in the toolbar;
//! values reach the page as call arguments, never as script text.
use crate::logins::{self, plain};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The helper's script world, on both platforms.
pub const WORLD: &str = "rust-browser-forms";
/// The helper's channel to the browser: WebKit's message handler on Linux, a
/// DevTools binding on Windows. Only the helper's world has it.
pub const CHANNEL: &str = "rustBrowserForms";
/// The helper itself.
pub const SCRIPT: &str = include_str!("forms.js");
/// The longest message the helper may send.
pub const MAX_MESSAGE: usize = 16 * 1024;
const MAX_VALUE: usize = 256;

/// The contact fields the helper may report, by autocomplete token.
pub const CONTACT_FIELDS: [&str; 15] = [
    "name",
    "given-name",
    "additional-name",
    "family-name",
    "email",
    "tel",
    "organization",
    "street-address",
    "address-line1",
    "address-line2",
    "address-level1",
    "address-level2",
    "postal-code",
    "country",
    "country-name",
];

/// What the helper reports. Its `Debug` output leaves out passwords and
/// contact values.
#[derive(Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Message {
    /// The page has a login form, or a contact form.
    Fields {
        origin: String,
        login: bool,
        contact: bool,
    },
    /// A login was submitted.
    Login {
        origin: String,
        username: String,
        password: String,
    },
    /// Contact details were submitted.
    Contact {
        origin: String,
        values: BTreeMap<String, String>,
    },
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fields {
                origin,
                login,
                contact,
            } => f
                .debug_struct("Fields")
                .field("origin", origin)
                .field("login", login)
                .field("contact", contact)
                .finish(),
            Self::Login { origin, .. } => f
                .debug_struct("Login")
                .field("origin", origin)
                .finish_non_exhaustive(),
            Self::Contact { origin, values } => f
                .debug_struct("Contact")
                .field("origin", origin)
                .field("fields", &values.keys().collect::<Vec<_>>())
                .finish_non_exhaustive(),
        }
    }
}

impl Message {
    pub fn origin(&self) -> &str {
        match self {
            Self::Fields { origin, .. }
            | Self::Login { origin, .. }
            | Self::Contact { origin, .. } => origin,
        }
    }
}

/// A message from the helper, if it is well formed and within limits.
pub fn read(body: &str) -> Option<Message> {
    if body.len() > MAX_MESSAGE {
        return None;
    }
    let message: Message = serde_json::from_str(body).ok()?;
    let ok = match &message {
        Message::Fields { .. } => true,
        Message::Login {
            username, password, ..
        } => logins::valid_username(username) && logins::valid_password(password),
        Message::Contact { values, .. } => {
            !values.is_empty()
                && values.iter().all(|(field, value)| {
                    CONTACT_FIELDS.contains(&field.as_str())
                        && !value.trim().is_empty()
                        && plain(value, MAX_VALUE)
                })
        }
    };
    ok.then_some(message)
}

/// The origin passwords are saved under for a page at `url`.
pub use crate::logins::origin;

/// Merge newly submitted contact details into the saved ones (JSON), keeping
/// only known fields.
pub fn merge_contact(saved: Option<&str>, values: BTreeMap<String, String>) -> String {
    let mut merged: BTreeMap<String, String> = saved
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    merged
        .retain(|field, value| CONTACT_FIELDS.contains(&field.as_str()) && plain(value, MAX_VALUE));
    merged.extend(values);
    serde_json::to_string(&merged).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_leaves_out_passwords_and_contact_values() {
        let login = read(
            r#"{"kind":"login","origin":"https://a.test","username":"me","password":"hunter2-secret"}"#,
        );
        let contact =
            read(r#"{"kind":"contact","origin":"https://a.test","values":{"email":"me@a.test"}}"#);
        let shown = format!("{login:?} {contact:?}");
        assert!(shown.contains("https://a.test") && shown.contains("email"));
        assert!(!shown.contains("hunter2-secret") && !shown.contains("me@a.test"));
        assert!(!shown.contains("\"me\""));
    }

    #[test]
    fn only_bounded_well_formed_messages_are_read() {
        assert_eq!(
            read(r#"{"kind":"login","origin":"https://a.test","username":"me","password":"pw"}"#),
            Some(Message::Login {
                origin: "https://a.test".into(),
                username: "me".into(),
                password: "pw".into(),
            })
        );
        assert!(
            read(r#"{"kind":"fields","origin":"https://a.test","login":true,"contact":false}"#)
                .is_some()
        );
        for bad in [
            r#"{"kind":"login","origin":"https://a.test","username":"me","password":""}"#
                .to_string(),
            r#"{"kind":"login","origin":"https://a.test","username":"a\nb","password":"pw"}"#
                .into(),
            format!(
                r#"{{"kind":"login","origin":"o","username":"me","password":"{}"}}"#,
                "p".repeat(1025)
            ),
            r#"{"kind":"contact","origin":"https://a.test","values":{"cc-number":"4111"}}"#.into(),
            r#"{"kind":"contact","origin":"https://a.test","values":{}}"#.into(),
            r#"{"kind":"login","origin":"o","username":"me","password":"pw","extra":1}"#.into(),
            r#"{"kind":"run","code":"x"}"#.into(),
            "x".repeat(MAX_MESSAGE + 1),
        ] {
            assert_eq!(read(&bad), None, "{bad}");
        }
    }

    #[test]
    fn contact_details_merge_known_fields_only() {
        let first = merge_contact(None, BTreeMap::from([("email".into(), "a@b.test".into())]));
        let saved = r#"{"email":"old@b.test","tel":"123","cc-number":"4111"}"#;
        let merged: BTreeMap<String, String> = serde_json::from_str(&merge_contact(
            Some(saved),
            BTreeMap::from([("email".into(), "new@b.test".into())]),
        ))
        .unwrap();
        assert_eq!(first, r#"{"email":"a@b.test"}"#);
        assert_eq!(merged.get("email").map(String::as_str), Some("new@b.test"));
        assert_eq!(merged.get("tel").map(String::as_str), Some("123"));
        assert!(!merged.contains_key("cc-number"));
    }

    #[test]
    fn the_script_reports_only_what_the_browser_reads() {
        for field in CONTACT_FIELDS {
            assert!(SCRIPT.contains(&format!("'{field}'")), "{field}");
        }
        assert!(SCRIPT.contains(CHANNEL));
        assert!(!SCRIPT.contains("cc-"));
    }
}
