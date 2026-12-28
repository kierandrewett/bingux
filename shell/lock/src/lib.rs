//! The Bingux lock screen: an `ext-session-lock-v1` client that draws the screen with bingux-ui and checks the password with
//! PAM in this process.
//!
//! - [`model`]: what the screen says and does in each state of the authentication, with no I/O.
//! - [`app`]: the program: the PAM conversations, the typed secret, the account and the clock, wired to the screen.
//! - [`osd`]: the volume card and the keys that change the volume.
//! - [`statusd`]: the status daemon's metrics feed, which the bar's system monitor pill reads.
//! - [`layouts`]: the keyboard layouts of the bar's selector and the change of layout, through the top-bar plugin's exports.
//! - [`account`] and [`clock`]: what the screen shows about the user and the time.

pub mod account;
pub mod app;
pub mod clock;
pub mod indicators;
pub mod layouts;
pub mod model;
pub mod osd;
pub mod statusd;
