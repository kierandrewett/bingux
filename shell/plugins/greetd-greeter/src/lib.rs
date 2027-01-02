//! `greetd-greeter`: the login greeter, a native Gnoblin plugin in the greeter's own Gnoblin session (`design/surfaces/greetd-greeter.md`).
//!
//! ```kdl
//! greetd-greeter {
//!     path "/path/to/libbingux_shell_greetd_greeter.so"
//!     socket "/run/greetd.sock"                // greetd's socket, default $GREETD_SOCK
//!     session-program "bingux-session"         // the program that lists accounts and sessions and remembers the choice
//! }
//! ```
//!
//! Every output gets a backdrop: the tint, the account's wallpaper (its blurred copy when there is one) and a black scrim at 0.18.
//! The primary output also gets the compact kiosk card: the account, its prompt, the session link and "Switch user". The card takes
//! the keyboard. The bar over it is the top bar plugin in its `greeter` context, and the Control Centre it opens is the control
//! centre plugin in the same context.
//!
//! greetd's socket is spoken to on two workers ([`link`]): the plugin thread never waits on it. The programs the QML started
//! (`bingux-session users`, `sessions`, `recall`, `biometrics`, `remember`) run on workers too ([`commands`]).

pub mod auth;
pub mod catalog;
pub mod commands;
pub mod content;
pub mod core;
pub mod greetd;
pub mod greeter;
pub mod link;
pub mod plugin;
pub mod ui;

pub use plugin::run;

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
