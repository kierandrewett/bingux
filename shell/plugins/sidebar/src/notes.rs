//! The Notes panel (`SidebarNotes.qml`): one rich-text note, kept in `sidebar-notes.ini` as Markdown.
//!
//! The editor is `bingux_ui::rich_editor`. Every change is handed to the [`Store`](crate::store::Store), which writes the newest
//! text of the file off the plugin's thread, so a note typed a moment before the sidebar goes is still saved.

use std::path::PathBuf;
use std::rc::Rc;

use bingux_ui::embed::view::*;
use bingux_ui::rich_editor::{rich_editor, use_rich_editor};

use crate::ini::{self, Ini};

/// The file.
pub fn file() -> PathBuf {
    ini::config_dir().join("sidebar-notes.ini")
}

/// What the file holds.
pub fn load(base: &Ini) -> String {
    base.get("note").unwrap_or_default().to_owned()
}

/// What the panel is made from.
#[derive(Clone)]
pub struct NotesPane {
    /// The note the file held when the sidebar started.
    pub text: Rc<str>,
    /// Keeps a note: the text of the whole note.
    pub save: Rc<dyn Fn(String)>,
    /// Changes whenever the panel is to take the keyboard (`Face::focus_stamp`).
    pub stamp: u64,
    /// The panel is the one on show.
    pub shown: bool,
}

impl PartialEq for NotesPane {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.save, &other.save)
            && self.stamp == other.stamp
            && self.shown == other.shown
    }
}

impl Component for NotesPane {
    fn render(&self) -> impl IntoElement {
        let start = Rc::clone(&self.text);
        let note = use_rich_editor(move || start.to_string());
        let id = use_a11y();
        use_side_effect_with_deps(
            &(self.stamp, self.shown),
            move |(_, shown): &(u64, bool)| {
                if *shown {
                    id.request_focus();
                }
            },
        );
        let save = Rc::clone(&self.save);
        rect().width(Size::fill()).height(Size::fill()).child(
            rich_editor(note)
                .placeholder("Write a note\u{2026} Type / for commands")
                .label("Notes")
                .a11y_id(id)
                .on_change(move |markdown: String| save(markdown)),
        )
    }
}
