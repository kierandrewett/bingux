//! The system monitor and the calendar of the Bingux shell, with the workers that feed them.
//!
//! The top bar shows them in its popups and the sidebar in its panes: the views ([`ui`]), what they read ([`model`]) and what
//! feeds them ([`desk`]) are here once, and each plugin supplies the surface and answers [`ui::Actions`].

pub mod applications;
pub mod calendar;
pub mod calendar_state;
pub mod desk;
pub mod metrics;
pub mod model;
pub mod monitor;
pub mod preferences;
pub mod process_action;
pub mod readout;
pub mod records;
pub mod services;
pub mod tips;
pub mod tooltip;
pub mod ui;
pub mod wire;
