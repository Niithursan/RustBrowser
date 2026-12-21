//! Saved passwords and form data on Linux, kept in the desktop keyring (the
//! Secret Service: GNOME Keyring, KWallet and others) as GNOME Web does. The
//! keyring encrypts the items and unlocks them with the user's login; Rust
//! Browser keeps no copy and writes no cryptography of its own.
//!
//! Every item carries the profile it belongs to, so profiles never see each
//! other's passwords. Calls are asynchronous and their callbacks run on the UI
//! thread from GTK's main loop; the keyring may ask the user to unlock it.
use gtk::glib::{self, Cast};
use libsecret::{
    Collection, CollectionFlags, Schema, SchemaAttributeType, SchemaFlags, SearchFlags, Service,
    prelude::*,
};
use rust_browser::password_import::Login;
use std::{collections::HashMap, path::Path};
use webkit2gtk::gio;

/// The schema name the keyring shows and searches by.
const SCHEMA: &str = "org.rustbrowser.Credentials";
/// A login, or the profile's saved contact details.
const PASSWORD: &str = "password";
const CONTACT: &str = "contact";
/// The most saved logins listed for one site.
pub const MAX_LOGINS: usize = rust_browser::logins::MAX_PER_SITE;

fn schema() -> Schema {
    let attributes = HashMap::from([
        ("profile", SchemaAttributeType::String),
        ("kind", SchemaAttributeType::String),
        ("origin", SchemaAttributeType::String),
        ("username", SchemaAttributeType::String),
    ]);
    Schema::new(SCHEMA, SchemaFlags::NONE, attributes)
}

/// A keyring for one profile.
#[derive(Clone)]
pub struct Keyring {
    /// Names the profile in every item: part of a digest of its folder.
    profile: String,
}

/// What the keyring reported when it could not do something.
fn reason(error: &glib::Error) -> String {
    format!(
        "The keyring could not be used ({}). Check that a keyring such as GNOME Keyring or KWallet is running and unlocked.",
        error.message()
    )
}

/// What the user is told when the keyring stays locked.
const LOCKED: &str = "The keyring is locked. Unlock it, then try again.";

/// What to do when the keyring is locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhenLocked {
    /// Ask the user to unlock it.
    Ask,
    /// Report it, without asking.
    Report,
}

/// Make sure the keyring new logins are saved in is unlocked: a locked one is
/// an error, or, with [`WhenLocked::Ask`], unlocked first, which may ask the
/// user. A keyring that does not exist yet has nothing to unlock.
fn need_unlocked(locked: WhenLocked, done: impl FnOnce(Result<(), String>) + 'static) {
    Collection::for_alias(
        None::<&Service>,
        libsecret::COLLECTION_DEFAULT,
        CollectionFlags::NONE,
        gio::Cancellable::NONE,
        move |found| {
            let collection = match found {
                Ok(Some(collection)) if collection.is_locked() => {
                    if locked == WhenLocked::Report {
                        return done(Err(LOCKED.into()));
                    }
                    collection
                }
                Ok(_) => return done(Ok(())),
                Err(error) => return done(Err(reason(&error))),
            };
            collection.service().unlock(
                &[collection.clone().upcast()],
                gio::Cancellable::NONE,
                move |opened| {
                    done(match opened {
                        // Dismissing the prompt opens nothing and is no error.
                        Ok(opened) if opened.is_empty() => Err(LOCKED.into()),
                        Ok(_) => Ok(()),
                        Err(error) => Err(reason(&error)),
                    })
                },
            );
        },
    );
}

/// Delete every item that has `attributes`.
fn clear_items(attributes: HashMap<&str, &str>, done: impl FnOnce(Result<(), String>) + 'static) {
    libsecret::password_clear(
        Some(&schema()),
        attributes,
        gio::Cancellable::NONE,
        move |result| match result {
            // Nothing saved is nothing to clear.
            Err(e) if e.matches(gio::IOErrorEnum::NotFound) => done(Ok(())),
            other => done(other.map_err(|e| reason(&e))),
        },
    );
}

impl Keyring {
    /// The keyring items of the profile in `folder`.
    pub fn for_profile(folder: &Path) -> Self {
        use std::os::unix::ffi::OsStrExt;
        let digest = glib::compute_checksum_for_data(
            glib::ChecksumType::Sha256,
            folder.as_os_str().as_bytes(),
        )
        .map(|d| d[..32].to_string())
        .unwrap_or_default();
        Self { profile: digest }
    }

    fn attributes<'a>(&'a self, kind: &'a str) -> HashMap<&'a str, &'a str> {
        HashMap::from([("profile", self.profile.as_str()), ("kind", kind)])
    }

    /// Save `password` for `username` on `origin`, replacing a saved one.
    pub fn save_login(
        &self,
        origin: &str,
        username: &str,
        password: &str,
        done: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let mut attributes = self.attributes(PASSWORD);
        attributes.insert("origin", origin);
        attributes.insert("username", username);
        let label = format!("Rust Browser: {username} on {origin}");
        libsecret::password_store(
            Some(&schema()),
            attributes,
            Some(libsecret::COLLECTION_DEFAULT),
            &label,
            password,
            gio::Cancellable::NONE,
            move |result| done(result.map_err(|e| reason(&e))),
        );
    }

    /// Add `logins` one after another, since the keyring takes one at a time:
    /// `done` gets how many were saved and, if it stopped before the last, why.
    pub fn save_logins(
        &self,
        logins: Vec<Login>,
        done: impl FnOnce(usize, Option<String>) + 'static,
    ) {
        self.save_next(logins.into_iter(), 0, done);
    }

    fn save_next(
        &self,
        mut rest: std::vec::IntoIter<Login>,
        saved: usize,
        done: impl FnOnce(usize, Option<String>) + 'static,
    ) {
        let Some(login) = rest.next() else {
            return done(saved, None);
        };
        let keyring = self.clone();
        self.save_login(
            &login.origin,
            &login.username,
            &login.password,
            move |result| match result {
                Ok(()) => keyring.save_next(rest, saved + 1, done),
                Err(error) => done(saved, Some(error)),
            },
        );
    }

    /// Every login's site and username, sorted. A keyring still locked since
    /// the session began does not list its logins (a search finds nothing, or
    /// only digests of them), and that is an error rather than a shorter list: an
    /// import planned against it would replace the logins it cannot see.
    pub fn logins(
        &self,
        locked: WhenLocked,
        done: impl FnOnce(Result<Vec<(String, String)>, String>) + 'static,
    ) {
        let attributes: HashMap<String, String> = self
            .attributes(PASSWORD)
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        need_unlocked(locked, move |unlocked| {
            if let Err(error) = unlocked {
                return done(Err(error));
            }
            libsecret::password_search(
                Some(&schema()),
                attributes
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect(),
                SearchFlags::ALL,
                gio::Cancellable::NONE,
                move |result| {
                    done(result.map_err(|e| reason(&e)).and_then(|items| {
                        let mut logins = items
                            .iter()
                            .map(|item| {
                                let attributes = item.attributes();
                                Some((
                                    attributes.get("origin")?.clone(),
                                    attributes.get("username")?.clone(),
                                ))
                            })
                            .collect::<Option<Vec<_>>>()
                            .ok_or(LOCKED)?;
                        logins.sort();
                        logins.dedup();
                        Ok(logins)
                    }))
                },
            );
        });
    }

    /// The usernames saved for `origin`, without unlocking any password.
    pub fn usernames(
        &self,
        origin: &str,
        done: impl FnOnce(Result<Vec<String>, String>) + 'static,
    ) {
        let mut attributes = self.attributes(PASSWORD);
        attributes.insert("origin", origin);
        libsecret::password_search(
            Some(&schema()),
            attributes,
            SearchFlags::ALL,
            gio::Cancellable::NONE,
            move |result| {
                done(result.map_err(|e| reason(&e)).map(|items| {
                    let mut names: Vec<String> = items
                        .iter()
                        .filter_map(|item| item.attributes().get("username").cloned())
                        .collect();
                    names.sort();
                    names.dedup();
                    names.truncate(MAX_LOGINS);
                    names
                }))
            },
        );
    }

    /// The password saved for `username` on `origin`, if any. The keyring
    /// is unlocked first, which may ask the user: when it stays locked, that is the
    /// answer, not a missing password.
    pub fn password(
        &self,
        origin: &str,
        username: &str,
        done: impl FnOnce(Result<Option<String>, String>) + 'static,
    ) {
        let (keyring, origin, username) = (self.clone(), origin.to_string(), username.to_string());
        need_unlocked(WhenLocked::Ask, move |unlocked| {
            if let Err(error) = unlocked {
                return done(Err(error));
            }
            let mut attributes = keyring.attributes(PASSWORD);
            attributes.insert("origin", &origin);
            attributes.insert("username", &username);
            libsecret::password_lookup(
                Some(&schema()),
                attributes,
                gio::Cancellable::NONE,
                move |result| {
                    done(
                        result
                            .map(|p| p.map(|p| p.to_string()))
                            .map_err(|e| reason(&e)),
                    )
                },
            );
        });
    }

    /// Delete the login of `username` on `origin`. The keyring is unlocked first,
    /// which may ask the user: a locked one skips its items without an error.
    pub fn delete_login(
        &self,
        origin: &str,
        username: &str,
        done: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let (keyring, origin, username) = (self.clone(), origin.to_string(), username.to_string());
        need_unlocked(WhenLocked::Ask, move |unlocked| {
            if let Err(error) = unlocked {
                return done(Err(error));
            }
            let mut attributes = keyring.attributes(PASSWORD);
            attributes.insert("origin", &origin);
            attributes.insert("username", &username);
            clear_items(attributes, done);
        });
    }

    /// Save the profile's contact details (JSON of field kind to value).
    pub fn save_contact(&self, json: &str, done: impl FnOnce(Result<(), String>) + 'static) {
        libsecret::password_store(
            Some(&schema()),
            self.attributes(CONTACT),
            Some(libsecret::COLLECTION_DEFAULT),
            "Rust Browser: contact details for filling forms",
            json,
            gio::Cancellable::NONE,
            move |result| done(result.map_err(|e| reason(&e))),
        );
    }

    /// Whether contact details are saved, without unlocking them.
    pub fn has_contact(&self, done: impl FnOnce(bool) + 'static) {
        libsecret::password_search(
            Some(&schema()),
            self.attributes(CONTACT),
            SearchFlags::NONE,
            gio::Cancellable::NONE,
            move |result| done(result.is_ok_and(|items| !items.is_empty())),
        );
    }

    /// The profile's saved contact details (JSON), if any.
    pub fn contact(&self, done: impl FnOnce(Result<Option<String>, String>) + 'static) {
        libsecret::password_lookup(
            Some(&schema()),
            self.attributes(CONTACT),
            gio::Cancellable::NONE,
            move |result| {
                done(
                    result
                        .map(|p| p.map(|p| p.to_string()))
                        .map_err(|e| reason(&e)),
                )
            },
        );
    }

    /// Delete every saved login (`passwords`) or the contact details of this
    /// profile; other profiles' items are untouched.
    pub fn clear(&self, passwords: bool, done: impl FnOnce(Result<(), String>) + 'static) {
        clear_items(
            self.attributes(if passwords { PASSWORD } else { CONTACT }),
            done,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_have_separate_items() {
        let a = Keyring::for_profile(Path::new("/home/me/.local/share/rust-browser/v0.1"));
        let b = Keyring::for_profile(Path::new(
            "/home/me/.local/share/rust-browser/v0.1/profiles/p2",
        ));
        assert_eq!(a.profile.len(), 32);
        assert_ne!(a.profile, b.profile);
        assert_eq!(
            a.attributes(PASSWORD).get("profile"),
            Some(&a.profile.as_str())
        );
        assert_eq!(a.attributes(CONTACT).get("kind"), Some(&CONTACT));
    }
}
