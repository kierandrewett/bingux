//! `search`: the launcher. One input above the middle of the screen, a list of what the daemon found under it and a side pane
//! that previews a file (`design/surfaces/search.md`).
//!
//! ```kdl
//! search {
//!     path "/path/to/bingux-shell-search"
//!     bar-height 32        // logical pixels the top bar reserves, default 32
//!     dock-clearance 104   // logical pixels the dock reserves, default 104 (also kept clear under the card, as the QML did)
//! }
//! search-keys {
//!     path "/path/to/libbingux_search_keys.so"   // the bare Super tap; it needs the compositor's input path
//! }
//! ```
//!
//! The card is a popup of the shell host, tight to the card: its corners, outlines, shadows and the blur behind it are node
//! effects. It is opened by a bare Super tap (`search-keys` sends [`events::TAP`]), by the top bar's search button
//! (`bingux.panel.request`) and by the exports `search::open`, `search::close`, `search::toggle` and `search::query`; it closes on
//! Escape, a press outside it, another panel opening and a successful activation.

pub mod browser;
pub mod content;
pub mod core;
pub mod daemon;
pub mod dock;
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
pub mod thumbs;
pub mod tip;
pub mod ui;
pub mod view;
pub mod words;

pub use plugin::run;
