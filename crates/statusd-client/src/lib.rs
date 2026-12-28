//! The reading side of `bingux-statusd`'s metrics feed (`$XDG_RUNTIME_DIR/bingux/metrics-v1.sock`).
//!
//! The daemon writes one JSON record a line to every client that connects (`services/statusd/README.md`). Two programs read
//! it: the shell's plugins (the top bar's readout and the metrics popup, the sidebar's System pane) and the lock screen, which
//! is a program of its own that must not depend on the plugin host. This crate is what both share, with no UI, no compositor
//! and no threads of its own:
//!
//! - [`record`] checks a line against the contract and reads it ([`record::parse`]), and keeps the history of the samples;
//! - [`input`] reads the keyboard layouts the top-bar plugin's `top-bar::keyboard` export answers;
//! - [`feed`] is the blocking worker loop: connect, read, reconnect with a backoff, and drop a feed that went quiet;
//! - [`metrics`] is what the readouts show of the records so far, written by [`metrics::Metrics::apply`];
//! - [`readout`], [`monitor`] and [`preferences`] are the words and the choices of the CPU and memory readout
//!   (`SystemMetrics.qml`).

pub mod feed;
pub mod input;
pub mod metrics;
pub mod monitor;
pub mod preferences;
pub mod readout;
pub mod record;
pub mod sample;
