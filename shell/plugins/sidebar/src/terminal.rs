//! The Terminal panel (`SidebarTerminal`): the user's shell on a pseudo-terminal, drawn by `bingux_ui::terminal`.
//!
//! The shell starts when the panel is first shown and keeps running while the panel is hidden, the sidebar is closed or it
//! changes edge: the session lives in the panel's hooks, and the panel is kept (`face::Face::loaded`). When the sidebar opens or
//! the panel is chosen, the terminal takes the keyboard (`focusContent`).

use bingux_ui::embed::view::*;
use bingux_ui::terminal::{TerminalConfig, TerminalSession, terminal};

/// The panel.
#[derive(Clone, PartialEq)]
pub struct TerminalPane {
    /// Changes whenever the panel is to take the keyboard (`Face::focus_stamp`).
    pub stamp: u64,
    /// The panel is the one on show.
    pub shown: bool,
}

impl Component for TerminalPane {
    fn render(&self) -> impl IntoElement {
        let session = use_hook(|| TerminalSession::spawn(TerminalConfig::shell()));
        let id = use_a11y();
        use_side_effect_with_deps(
            &(self.stamp, self.shown),
            move |(_, shown): &(u64, bool)| {
                if *shown {
                    id.request_focus();
                }
            },
        );
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .child(terminal(session).label("Sidebar terminal").a11y_id(id))
    }
}
