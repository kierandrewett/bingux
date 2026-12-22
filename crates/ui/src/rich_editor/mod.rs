//! A rich text editor for notes: proportional text with a caret, a selection and undo, over a document of blocks that is read
//! from and written to Markdown.
//!
//! | Item | What it is |
//! | ---- | ---------- |
//! | [`use_rich_editor`], [`RichEditorHandle`] | One note being edited, shared by the views that show it; `markdown()` and `set_markdown(..)` |
//! | [`rich_editor`] / [`RichEditorView`] | The editing surface, the slash menu and the context menu |
//! | [`Editor`] | The engine under it: the document, the selection, the history, every operation a key or a menu runs |
//! | [`Document`], [`Block`], [`Kind`], [`Style`] | The model: paragraphs, headings, quotes, list items, code, rules and table cells of styled runs |
//! | [`from_markdown`], [`to_markdown`] | The note as Markdown |
//! | [`COMMANDS`], [`search`], [`token`] | The slash menu's commands, its search and the text that opens it |
//!
//! ```ignore
//! let note = use_rich_editor(|| saved_markdown.clone());
//! rich_editor(note)
//!     .placeholder("Write a note… Type / for commands")
//!     .on_change(move |markdown| save_later(markdown))
//! ```
//!
//! The text is what a person sees: a heading is a larger, bold block, a bulleted item has its bullet, and the Markdown that made
//! them is gone. Typing the Markdown makes the block (`# `, `- `, `1. `, `> `, ` ``` `) or the span (`**bold**`, `*italic*`,
//! `~~strike~~`, `` `code` ``, `[text](address)`) as soon as its last character is typed. `text_editor` is the other editor: a
//! grid of monospace cells for code. This one lays text out with the proportions of its face and wraps it at the box's width.

mod commands;
mod edit;
mod handle;
mod markdown;
mod model;
#[cfg(all(test, feature = "testing"))]
mod tests;
mod view;

pub use commands::{
    COMMANDS, Glyph, HEADING_ROWS, MENU_ROWS, MenuAction, MenuKey, MenuRow, SlashCommand, search,
    token,
};
pub use edit::{Editor, Format};
pub use handle::{RichEditorHandle, use_rich_editor};
pub use markdown::{from_markdown, to_markdown};
pub use model::{Block, Document, Kind, Mark, Pos, Run, Selection, Style};
pub use view::{RichEditorView, rich_editor};
