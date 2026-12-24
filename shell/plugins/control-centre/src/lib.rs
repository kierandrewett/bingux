//! `control-centre`: the quick-settings card of the desktop and the pages behind it, as a native Gnoblin plugin.
//!
//! ```kdl
//! control-centre {
//!     path "/path/to/libbingux_shell_control_centre.so"
//! }
//! ```
//!
//! The block takes no other key: which optional tiles show is a Bingux preference (`desktop.control_centre` and
//! `desktop.control_order` in `bingux.toml`, which Customise writes), and the sound, network and power state comes from the
//! system. These environment variables are read once; the QML shell reads the first three the same way:
//!
//! | Variable                 | Effect                                                                                |
//! | ------------------------ | ------------------------------------------------------------------------------------- |
//! | `BINGUX_REDUCED_MOTION`  | `1`: the card appears and its pages change at once                                    |
//! | `BINGUX_SETTINGS_BIN`    | The Settings program the buttons open, `bingux-settings` by default                   |
//! | `BINGUX_LOCK_BIN`        | The lock screen the Lock button starts, `bingux-lock` by default                      |
//! | `BINGUX_SESSION_INHIBIT` | The program that holds Keep Awake, in place of `gnome-session-inhibit`                |
//! | `BINGUX_GNOBLINCTL`      | The program that runs `session <verb>` for the power options, `gnoblinctl` by default |
//!
//! The card opens when the bar's Control Centre control emits `bingux.panel.request` ([`events`]), and `gnoblinctl` reaches it
//! through the exports `controls::panel` (`open`, `close`, `toggle`, `status`) and `controls::page` (a page name and
//! `--input`). The behaviour is documented in `design/surfaces/control-centre.md`.
//!
//! Once, at the first start of a session whose `bingux.toml` has no `layout_version` of 1 or no `control_layout`, the plugin
//! writes the layout the session runs with into it ([`import`]); `controls::layout-snapshot` answers that layout as JSON.

pub mod bsm;
pub mod events;
pub mod import;
pub mod layout;
pub mod model;
pub mod placement;
pub mod plugin;
pub mod prefs;
pub mod sources;
pub mod tailscale;
pub mod ui;
pub mod work;

pub use plugin::run;

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
