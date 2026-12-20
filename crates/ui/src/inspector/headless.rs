//! The inspector without a window: the parts that read a mounted tree and judge it.
//!
//! The devtools window, its plugin and the frame timing need the winit driver and are only
//! built with the `winit` feature (`inspector/mod.rs`). What does not need a window stays:
//! [`snapshot`] (a tree captured as plain data), the layout and accessibility checks that run
//! over it, and, for tests, the probes and state sweeps. A build without `winit` (an embed
//! host, its tests) takes this file as `crate::inspector`.

#[path = "a11y_checks.rs"]
mod a11y_checks;
#[path = "layout_checks.rs"]
pub(crate) mod layout_checks;
#[cfg(feature = "testing")]
#[path = "probe_checks/mod.rs"]
mod probe_checks;
#[path = "snapshot.rs"]
pub(crate) mod snapshot;
#[cfg(feature = "testing")]
#[path = "state_checks/mod.rs"]
pub(crate) mod state_checks;
