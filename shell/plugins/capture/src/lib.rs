//! The capture tool of the Bingux shell: the part that does not depend on a screen (`design/surfaces/capture.md`).
//!
//! - [`region`]: the selection and what moves, resizes and nudges it.
//! - [`options`]: the thirteen preferences, their file and the validation of a `configure` request.
//! - [`state`]: the tool's phases and what its shortcut and Escape do in each.
//!
//! The overlay, the toolbar and the plugin entry are not here. They need a way to get the screen's pixels and to write them to a file, and
//! Gnoblin's SDK has none; `design/surfaces/capture.md` says what is missing.

pub mod options;
pub mod region;
pub mod state;
