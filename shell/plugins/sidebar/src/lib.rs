//! `sidebar`: the edge sidebar of the Bingux shell (terminal, notes, system monitor, calendar, media and tasks), as a native
//! Gnoblin plugin.
//!
//! ```kdl
//! sidebar {
//!     path "/path/to/libbingux_shell_sidebar.so"
//! }
//! ```
//!
//! The block takes no other key. What the QML shell read from the Bingux preferences stays there (`desktop.sidebar`,
//! `desktop.sidebar_edge`, `desktop.layout.sidebar`, `desktop.dock`, see [`prefs`]), and what it remembered stays in the same
//! files (`~/.config/bingux/sidebar.ini` and the notes, tasks and system files, see [`saved`]).
//!
//! The behaviour is in `design/surfaces/sidebar.md`.

pub mod anim;
pub mod art;
pub mod core;
pub mod face;
pub mod geometry;
pub mod gesture;
pub mod ini;
pub mod panel;
pub mod prefs;
pub mod saved;
pub mod store;

use gnoblin::{Gnoblin, LogLevel};

/// The plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let prefs = prefs::Prefs::load().unwrap_or_default();
    let saved = saved::Saved::load(&saved::file());
    g.host().log_at(
        LogLevel::Info,
        &format!(
            "sidebar: {} on the {} edge, showing {}",
            if prefs.enabled { "on" } else { "off" },
            prefs.edge.unwrap_or(saved.edge).name(),
            saved.content.id()
        ),
    );
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
