//! What the browser and a page process share.
//!
//! - [`message`]: the messages between them, in our own small format, and the
//!   checks every received message passes. All platforms, no `unsafe`.
//! - [`session`]: the browser's rules for what a page process may send when.
//!   All platforms, no `unsafe`.
//! - `windows` and `host` (Windows only): starting a page process under the
//!   lockdown, shared memory and pipes, and the browser's side of one page
//!   process. Each page process gets a Windows container of its own
//!   (`windows/container.rs`), and one thread watches the memory of all of them
//!   (`windows/memory.rs`). `windows` and the modules in it are the only
//!   ones here and in the page program with `unsafe`; every block says why it
//!   is sound.

mod frame;
pub mod message;
pub mod session;

#[cfg(windows)]
mod conversation;
#[cfg(windows)]
pub mod host;
#[cfg(windows)]
pub mod windows;
