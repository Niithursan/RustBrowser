//! What the browser and a page process share.
//!
//! - [`message`]: the messages between them, in our own small format, and the
//!   checks every received message passes. All platforms, no `unsafe`.
//! - [`session`]: the browser's rules for what a page process may send when.
//!   All platforms, no `unsafe`.
//! - `windows` and `host` (Windows only): starting a page process under the
//!   lockdown, shared memory and pipes, and the browser's side of one page
//!   process. `windows` is the only module in the browser and the page program
//!   with `unsafe`; every block says why it is sound.

pub mod message;
pub mod session;

#[cfg(windows)]
pub mod host;
#[cfg(windows)]
pub mod windows;
