//! `window-motion`: how a window of the Bingux shell appears and goes, as a native Gnoblin plugin
//! (`design/surfaces/window-motion.md`).
//!
//! The plugin moves the window's own node: its `scale` and `opacity` about the middle of the window and its frame, as timed writes,
//! so the frame the window carries (its title bar and shadow) moves with it and the compositor plays the curve every frame whatever
//! the client does. Each motion starts from what is drawn, so one that arrives while another plays turns round where the window
//! is. It does not start over or queue, and nothing jumps.
//!
//! | Motion          | What moves                                  | Time   | Curve                                          |
//! | --------------- | ------------------------------------------- | ------ | ---------------------------------------------- |
//! | A window opens  | scale 0.9 to 1, opacity 0 to 1              | 280 ms | ease-out-expo; the fade is done at 0.45 of it  |
//! | A window closes | scale 1 to 0.94, opacity 1 to 0             | 180 ms | ease-out-quad                                  |
//! | A dialog opens  | scale along y 0.01 to 1, opacity 0 to 1     | 100 ms | ease-out-quad                                  |
//! | A dialog closes | scale along y 1 to 0.01                     | 100 ms | ease-out-quad                                  |
//!
//! A dialog is a window with a parent (`kind` `dialog` or `modal`). Minimise and restore are Gnoblin's own motion of the
//! `window-state` block (`minimize-duration`, `minimize-easing`), which a dock's `minimise_target` steers; maximise and the other
//! window-geometry motion are that block's too; a workspace switch is the bundled `workspace-slide`.
//!
//! A window that is closed is kept on screen for the motion (`linger_ms`) and let go when it ends, so every window carries a
//! `linger_ms` of its own from the moment it opens. The compositor's own fades and its slide of a window that a plugin places
//! elsewhere are `builtin_motion`; the plugin turns it off, so `window-fades` is off beside it:
//!
//! ```kdl
//! window-fades false
//! window-motion {
//!     path "/path/to/libbingux_shell_window_motion.so"
//! }
//! ```
//!
//! Reduced motion makes every motion instant.

pub mod curve;
mod motion;

use bingux_shell_host::Say;
use gnoblin::tree::Node;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::motion::Motion;

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    // With the compositor's own fades on, a window would fade twice.
    match seat(host) {
        Some(seat) => seat.set("builtin_motion", false)?,
        None => host.say(
            LogLevel::Warn,
            "window-motion: the tree has no seat, so the compositor's own window fades are not turned off",
        ),
    }
    Motion::install(g)?;
    Ok(())
}

/// The tree's seat, the first child of the root of class `seat`.
fn seat(host: &Host) -> Option<Node> {
    host.root()
        .ok()?
        .children()
        .ok()?
        .into_iter()
        .find(|node| node.class_name().is_ok_and(|class| class == "seat"))
}
