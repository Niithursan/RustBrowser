//! What the browser and its network process share. That process fetches from real
//! websites for every own-engine tab (decision record 0008).
//!
//! - [`message`]: the messages between them and the checks every received one passes.
//! - [`session`]: what the network process may say, and when.
//! - `host` (Windows only): the browser's side of the process, which starts one when it
//!   is needed and ends one that misbehaves.

pub mod message;
pub mod session;

#[cfg(windows)]
pub mod host;
