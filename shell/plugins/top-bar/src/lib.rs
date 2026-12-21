//! `top-bar`: the top bar of the Bingux shell and the popups it owns, as a Gnoblin program plugin.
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

pub mod applications;
pub mod calendar;
pub mod calendar_state;
pub mod clock;
pub mod config;
pub mod events;
pub mod layout;
pub mod metrics;
pub mod model;
pub mod plugin;
pub mod popups;
pub mod preferences;
pub mod process_action;
pub mod readout;
pub mod records;
pub mod services;
pub mod sources;
pub mod system;
pub mod tips;
pub mod tooltip;
pub mod tray;
pub mod ui;
pub mod wire;
pub mod words;

pub use plugin::run;
