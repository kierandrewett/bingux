//! A terminal: a program on a pseudo-terminal, and a view that draws its screen and sends it the keys.
//!
//! | Item | What it is |
//! | ---- | ---------- |
//! | [`TerminalSession`], [`TerminalConfig`] | The program and the grid its output builds; starts the shell and answers for its state |
//! | [`terminal`] / [`TerminalView`] | The view: the grid drawn, the keyboard, the pointer, the wheel |
//! | [`TerminalPalette`] | The colours: the Bingux scheme's sixteen, and the three the surface owns |
//! | [`use_session_state`] | The session's [`SessionState`], so an owner can say that the shell exited |
//! | [`TerminalBackend`], [`PtyBackend`] | What runs behind a session; the pseudo-terminal is one backend |
//!
//! ```ignore
//! let session = use_hook(|| TerminalSession::spawn(TerminalConfig::shell()));
//! terminal(session).label("Sidebar terminal")
//! ```
//!
//! **Threads.** Nothing here runs on the thread that draws. The program's output is read, parsed into the grid and
//! answered on four threads of the session's (see `session.rs`); the view takes the grid's lock only to paint and to answer a
//! pointer event, and the session's threads wake it when something changed. A root that is drawn into a buffer on a plugin
//! thread (`bingux_ui::embed`) therefore takes a wake from the host's waker, not a poll.
//!
//! **Look.** The cell grid is DejaVu Sans Mono at 14 px by default ([`crate::typography::terminal_family`]), the Bingux colour scheme, a block
//! cursor that does not blink (an outline while the terminal does not have the keyboard), a selection tint laid over the
//! cells with their text colours kept, and no scroll bar. The background is not painted: the surface behind shows through,
//! and only a cell that sets its own background paints one.
//!
//! **Keys and pointer.** Every key goes to the program, Tab and Escape included, as xterm sends it. Ctrl+Shift+C copies the
//! selection and Ctrl+Shift+V pastes (in bracketed-paste markers when the program asked for them). Shift with the paging keys
//! scrolls the history. A press and drag selects, a double click a word and a triple click a line; a program that has asked
//! for the mouse gets the press unless Shift is held. The wheel scrolls three lines a notch, or, on the alternate screen, sends
//! the arrow keys.

mod cell;
mod keys;
mod mouse;
mod paint;
mod palette;
mod session;
mod view;

#[cfg(all(test, feature = "testing"))]
mod tests;

pub use palette::TerminalPalette;
pub use session::{
    BackendInput, BackendIo, BackendOutput, ExitInfo, PtyBackend, SLICE, SessionState,
    TerminalBackend, TerminalConfig, TerminalSession, Updates,
};
pub(crate) use view::warm_fonts;
pub use view::{CellSize, DEFAULT_SIZE, TerminalView, terminal, use_session_state};
