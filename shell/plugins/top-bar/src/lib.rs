//! `top-bar`: the top bar of the Bingux shell and the popups it owns, as a Gnoblin program plugin.
//!
//! ```kdl
//! top-bar {
//!     path "/path/to/bingux-shell-top-bar"
//!     clock-seconds false         // show seconds in the clock
//!     metrics true                // the CPU and memory readout
//!     monitors "cpu" "memory"     // what the readout shows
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
pub mod readout;
pub mod sources;
pub mod tips;
pub mod ui;

pub use plugin::run;
