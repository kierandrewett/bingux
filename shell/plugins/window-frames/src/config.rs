//! The plugin's block of `config.kdl` (`g.config()`, `g.on_config`): how far the resize handles reach outside a window's edges.
//!
//! ```kdl
//! bingux-window-frames {
//!     path "/path/to/libbingux_shell_window_frames.so"
//!     resize-reach 20     // logical pixels outside each edge and corner that start a resize, 1 to 64
//! }
//! ```
//!
//! The key may be written as a property of the block too (`bingux-window-frames resize-reach=12`). A key with a mistake is
//! reported with its place and keeps its default.

use gnoblin::config::{Block, Problem};

/// The keys of the block.
const KEYS: &[&str] = &["path", "resize-reach"];

/// The reach the handles may be given, in logical pixels.
const REACH: std::ops::RangeInclusive<i64> = 1..=64;

/// What the block says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// How far the resize handles reach outside a window's edges, in logical pixels.
    pub resize_reach: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { resize_reach: 20.0 }
    }
}

/// The settings `block` gives, and a problem for each mistake; a key with a mistake keeps its default.
pub fn read(block: &Block) -> (Settings, Vec<Problem>) {
    let mut problems = block.unknown(KEYS);
    let mut settings = Settings::default();
    match block.get("resize-reach") {
        Ok(Some(found)) => match found.int() {
            Ok(pixels) if REACH.contains(&pixels) => settings.resize_reach = pixels as f64,
            Ok(pixels) => problems.push(found.problem(format!(
                "`resize-reach` is 1 to 64 logical pixels, not {pixels}"
            ))),
            Err(problem) => problems.push(problem),
        },
        Ok(None) => {}
        Err(problem) => problems.push(problem),
    }
    (settings, problems)
}
