//! `search`: the launcher. One input above the middle of the screen, a list of what the daemon found under it and a side pane
//! that previews a file (`design/surfaces/search.md`).
//!
//! ```kdl
//! search {
//!     path "/path/to/libbingux_shell_search.so"
//!     bar-height 32        // logical pixels the top bar reserves, default 32
//! }
//! overview false           // Gnoblin's bundled overview opens on the same Super tap
//! ```
//!
//! The room the dock reserves under the card is not a setting: the dock publishes its top edge and the card keeps clear of it
//! (`bingux_shell_host::dock_edge`), the larger of 104 and the edge while the dock is shown, 0 while it is hidden, and 0 while no
//! dock reports (the QML with `desktop.dock` off, `dockSafeInset`, `shell.qml:209`). An open card follows it as it changes.
//!
//! The card is a popup of the shell host, tight to the card: its corners, outlines, shadows and the blur behind it are node
//! effects. It is opened by a bare Super tap (the plugin's own input filter, [`tap`]), by the top bar's search button
//! (`bingux.panel.request`) and by the exports `search::open`, `search::close`, `search::toggle` and `search::query`; it closes on
//! Escape, a press outside it, another panel opening and a successful activation. The keys typed between the tap and the moment
//! the compositor gives the card the keyboard are held by the same filter and typed into the field ([`early`]).

pub mod browser;
pub mod content;
pub mod core;
pub mod daemon;
pub mod dock;
pub mod early;
pub mod events;
pub mod feedback;
pub mod groups;
pub mod layout;
pub mod look;
pub mod mask;
pub mod model;
pub mod plugin;
pub mod preview;
pub mod preview_card;
pub mod protocol;
pub mod tap;
pub mod thumbs;
pub mod tip;
pub mod ui;
pub mod view;
pub mod words;

pub use plugin::run;

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
