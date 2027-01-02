//! `installer`: the wizard of the OS installer, a kiosk card over the installer session's wallpaper (`design/surfaces/installer.md`).
//!
//! ```kdl
//! installer {
//!     path "/path/to/libbingux_shell_installer.so"
//!     socket "/run/bingux-installer.sock"   // the daemon's socket, default $BINGUX_INSTALLER_SOCKET or this
//!     bar-height 32                         // logical pixels the top bar reserves, default 32
//!     nmcli "nmcli"                         // programs, by name (a test names stand-ins)
//!     live-switch "bingux-live-switch"
//!     reboot "systemctl"
//! }
//! ```
//!
//! The card is the 16:9 kiosk card of `bingux_ui::desktop` in a node of its own, on the primary output; every output has the scrim.
//! The card takes the keyboard. The daemon is `bingux-installer-daemon`, on a unix socket, one request for each connection.

pub mod assets;
pub mod client;
pub mod content;
pub mod core;
pub mod exec;
pub mod network;
pub mod partitions;
pub mod plugin;
pub mod probe;
pub mod schema;
pub mod state;
pub mod timezones;
pub mod ui;
pub mod wizard;

pub use plugin::run;

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
