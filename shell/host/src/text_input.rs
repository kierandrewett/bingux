//! The text field of the window with the keyboard, as the compositor's seat tells it: whether there is one, where its caret is, and
//! the call that types a string into it.
//!
//! The seat's `text_input` is true while the focused window has an enabled text input, and `caret` is the caret's rectangle
//! (x, y, width, height) in the layout's logical pixels, the space the outputs are in, or empty when the field did not say.
//! `commit_text` types a string into the enabled text input as an input method does. A plugin that needs them reads them here and
//! keeps no copy: what the seat says now is what is true.

use std::rc::Rc;

use gnoblin::tree::Value;
use gnoblin::{Host, Result};

/// Where a text field's caret is, in the layout's logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    /// The left edge.
    pub x: f64,
    /// The top edge.
    pub y: f64,
    /// The width: a caret drawn as a bar may have none.
    pub width: f64,
    /// The height of the line.
    pub height: f64,
}

/// Whether the window with the keyboard has a text field that can be typed into now. A compositor that does not tell says no.
pub fn text_field(host: &Host) -> bool {
    host.seat()
        .and_then(|seat| seat.is_text_input())
        .unwrap_or(false)
}

/// Where the focused text field's caret is, when there is a field and it said.
pub fn caret(host: &Host) -> Option<Caret> {
    match host.seat().ok()?.caret().ok()?[..] {
        [x, y, width, height] => Some(Caret {
            x,
            y,
            width,
            height,
        }),
        _ => None,
    }
}

/// Types `text` into the focused window's text field and calls `done` with the compositor's answer: nothing when it took the text,
/// else the reason it did not (`no-text-input`: there is no enabled text field; `locked`: the session is locked).
///
/// # Errors
///
/// The call could not be made: the tree has no seat, or the compositor has no `commit_text`.
pub fn commit_text(
    host: &Host,
    text: &str,
    done: impl FnOnce(std::result::Result<(), String>) + 'static,
) -> Result<()> {
    host.seat()?
        .call_with(
            "commit_text",
            &[Value::Text(text.to_owned())],
            move |answer| {
                done(match answer.error {
                    None => Ok(()),
                    Some(error) => Err(error),
                });
            },
        )
        .map(|_| ())
}

/// Calls `changed` when the focused window gains or loses an enabled text field. It only says so: what the field is now is for the
/// caller to read with [`text_field`].
///
/// # Errors
///
/// A subscription was refused.
pub fn on_text_field_change(host: &Host, changed: &Rc<dyn Fn()>) -> Result<()> {
    let changed = Rc::clone(changed);
    host.on_class_property_changed("seat", "text_input", move |_, _, _| changed())
        .map(|_| ())
}

/// The window that has the keyboard, by its node's id. None while no window has it: a card of the shell holds it, or nothing.
pub fn focused_window(host: &Host) -> Option<u64> {
    let focus = host.seat().ok()?.focus().ok()??;
    (focus.class_name().ok()? == "window").then(|| focus.id().0)
}

/// Calls `changed` when the keyboard moves from one holder to another. It only says so: who has it is for the caller to read with
/// [`focused_window`].
///
/// # Errors
///
/// A subscription was refused.
pub fn on_focus_change(host: &Host, changed: &Rc<dyn Fn()>) -> Result<()> {
    let changed = Rc::clone(changed);
    host.on_class_property_changed("seat", "focus", move |_, _, _| changed())
        .map(|_| ())
}
