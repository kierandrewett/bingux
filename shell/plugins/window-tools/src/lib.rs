//! `window-tools`: the window menu, the not-responding dialog, the display labels and the first-login card of the Bingux shell.
//!
//! This crate holds the parts of them that need no compositor and no drawing, each with its tests: the rows of the window menu
//! ([`rows`]), which window the not-responding dialog is about ([`unresponsive`]), a display-label request and its numbering
//! ([`identify`]), and what the first-login card lists and when it shows ([`intro`]). The plugin that draws them with
//! `bingux_ui::desktop::{desk_menu, desk_dialog, display_label}` is not written yet (`design/surfaces/window-tools.md`).

pub mod identify;
pub mod intro;
pub mod rows;
pub mod unresponsive;
