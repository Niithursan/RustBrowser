//! Saved pages of real sites, for testing the own engine without visiting them (decision
//! record 0013). The pages belong to their sites, so they lie in a private repository;
//! this one has only the list of them ([`list`]).
//!
//! [`folder`] is how a page lies there and [`recording`] what the system engine showed for
//! it with scripts off. Both are read on every system. Saving and recording need WebView2,
//! so the program does them on Windows only, with the feature `system-engine`.
//!
//! [`own`] opens a saved page in the own engine, and [`compare`] says how that differs from
//! the recording. [`judge`] does both for every page, for pull requests: its report has
//! numbers and never anything from a page. [`budget`] does the same for the memory that each
//! page takes in a real page process (`page_process`), on Windows, and [`speed`] for the time.

pub mod answers;
pub mod budget;
#[cfg(feature = "system-engine")]
pub mod client;
pub mod compare;
pub mod failed;
pub mod folder;
pub mod judge;
pub mod list;
pub mod live;
pub mod own;
#[cfg(windows)]
pub mod page_process;
pub mod recording;
#[cfg(feature = "system-engine")]
pub mod robots;
pub mod speed;
pub mod tasks;
#[cfg(feature = "system-engine")]
pub mod trace;
#[cfg(all(windows, feature = "system-engine"))]
pub mod windows;
