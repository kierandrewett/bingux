//! System backends shared by Bingux Settings and the shell.
//!
//! One Rust API per domain, so the two cannot drift: each module reads a
//! snapshot of its domain, offers actions, and a [`Watch`] that says when to
//! read again. Nothing here draws, localises or needs an async runtime; the
//! callers turn errors and states into words.
//!
//! Every backend talks to its service over D-Bus, each call blocking the calling thread, and
//! takes a [`Bus`], so a test hands it a private bus with a [`testing::Fake`]
//! in place of NetworkManager, BlueZ, UPower and the others.
//!
//! Domains Gnoblin's services already cover for plugins (notifications, audio
//! levels and devices, MPRIS, battery for the bar, privacy indicators) are not
//! here; see `design/system-services.md`.

pub mod bluetooth;
pub mod brightness;
mod bus;
pub mod display;
mod error;
pub mod keyboard;
pub mod network;
pub mod power;
pub mod vpn;

pub use bus::{Bus, Props, SignalRule, Watch, watch_across};
pub use error::{Error, ErrorKind, Result};

#[cfg(feature = "testing")]
pub mod testing;
