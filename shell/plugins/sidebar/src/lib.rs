//! `sidebar`: the edge sidebar of the Bingux shell (terminal, notes, system monitor, calendar, media and tasks), as a native
//! Gnoblin plugin.
//!
//! ```kdl
//! sidebar {
//!     path "/path/to/libbingux_shell_sidebar.so"
//! }
//! ```
//!
//! The block takes no other key. What the QML shell read from the Bingux preferences stays there (`desktop.sidebar`,
//! `desktop.sidebar_edge`, `desktop.layout.sidebar`, `desktop.dock`, see [`prefs`]), and what it remembered stays in the same
//! files (`~/.config/bingux/sidebar.ini` and the notes, tasks and system files, see [`saved`]).
//!
//! The behaviour is in `design/surfaces/sidebar.md`.

pub mod anim;
pub mod art;
pub mod content;
pub mod core;
pub mod face;
pub mod geometry;
pub mod gesture;
pub mod ini;
pub mod menu;
pub mod panel;
pub mod plugin;
pub mod prefs;
pub mod saved;
pub mod store;
pub mod tasks;
pub mod ui;

use std::rc::Rc;

use gnoblin::Gnoblin;

use crate::panel::Panel;
use crate::ui::Bodies;

/// What each panel shows. The terminal and the notes have no body until their components are in bingux-ui: their slots stay
/// empty (`design/surfaces/sidebar.md`, "Panels").
struct PaneBodies {
    tasks: bingux_ui::embed::Shared<tasks::Tasks>,
}

impl Bodies for PaneBodies {
    fn body(
        &self,
        panel: Panel,
        actions: &face::SharedActions,
    ) -> Option<bingux_ui::embed::view::Element> {
        use bingux_ui::embed::view::IntoElement;
        match panel {
            Panel::Tasks => Some(
                tasks::TasksPane {
                    tasks: self.tasks.clone(),
                    actions: Rc::clone(actions),
                }
                .into_element(),
            ),
            _ => None,
        }
    }
}

/// The plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    plugin::run(g, |tasks| Rc::new(PaneBodies { tasks }))
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
