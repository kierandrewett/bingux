//! `top-bar`: the top bar of the Bingux shell and the popups it owns, as a native Gnoblin plugin.
//!
//! ```kdl
//! top-bar {
//!     path "/path/to/bingux-shell-top-bar"
//!     clock-seconds false         // show seconds in the clock
//!     metrics true                // the CPU and memory readout
//!     controls "vpn" "dnd"        // optional status icons: vpn, dnd, night-light, power
//! }
//! ```
//!
//! The behaviour is documented in `design/surfaces/top-bar.md`.

pub mod clock;
pub mod config;
pub mod events;
pub mod layout;
pub mod model;
pub mod plugin;
pub mod popups;
pub mod recording;
pub mod sources;
pub mod system;
pub mod tray;
pub mod ui;
pub mod words;
pub mod xkb;

pub use plugin::run;

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
