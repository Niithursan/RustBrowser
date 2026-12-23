//! What the browser shares with the programs it runs locked down: its page processes
//! and its network process.
//!
//! - `frame`: the format of every message, and the checks each received one passes.
//! - [`message`]: the messages between the browser and a page process. All platforms,
//!   no `unsafe`, like the two below.
//! - [`session`]: the browser's rules for what a page process may send when.
//! - [`network`]: the same for the network process, and its host.
//! - `windows` (Windows only): starting a process under the lockdown, shared memory and
//!   pipes. Each process gets a Windows container of its own (`windows/container.rs`)
//!   with exactly the permissions of its program (`windows/program.rs`), and one thread
//!   watches the memory of all of them (`windows/memory.rs`). `windows` and the modules
//!   in it are the only ones here and in the programs with `unsafe`; every block says
//!   why it is sound.
//! - `host` (Windows only): the browser's side of one page process. `conversation` is
//!   what it has in common with the network process's, and `outgoing` is what waits
//!   until the process reads it.

mod frame;
pub mod message;
pub mod network;
pub mod session;

#[cfg(windows)]
mod conversation;
#[cfg(windows)]
pub mod host;
#[cfg(windows)]
mod outgoing;
#[cfg(windows)]
pub mod windows;
