//! `dock`: the dock of the Bingux shell, as a native Gnoblin plugin.
//!
//! ```kdl
//! dock {
//!     path "/path/to/libbingux_shell_dock.so"
//! }
//! ```
//!
//! The block takes no other key: the dock's behaviour is a Bingux preference (`desktop.dock_*` in `bingux.toml`, which Settings
//! writes) and its pins, order and folders are saved there too. The behaviour is documented in `design/surfaces/dock.md`.

pub mod apps;
pub mod cards;
pub mod config;
pub mod control;
pub mod dock;
pub mod effects;
pub mod feeds;
pub mod foldercard;
pub mod folderhost;
pub mod folderops;
pub mod folders;
pub mod groups;
pub mod indicators;
pub mod launch;
pub mod layout;
pub mod live;
pub mod matching;
pub mod media;
pub mod menus;
pub mod motion;
pub mod plugin;
pub mod pointer;
pub mod popups;
pub mod state;
pub mod steam;
pub mod tips;
pub mod windows;

pub use plugin::run;

#[cfg(test)]
mod scenarios;
