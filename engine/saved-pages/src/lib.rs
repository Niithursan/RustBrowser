//! Saved pages of real sites, for testing the own engine without visiting them (decision
//! record 0013). The pages belong to their sites, so they lie in a private repository;
//! this one has only the list of them ([`list`]).
//!
//! [`folder`] is how a page lies there and [`recording`] what the system engine showed for
//! it with scripts off. Both are read on every system. Saving and recording need WebView2,
//! so the program does them on Windows only.

pub mod client;
pub mod folder;
pub mod list;
pub mod recording;
pub mod robots;
pub mod trace;
#[cfg(windows)]
pub mod windows;
