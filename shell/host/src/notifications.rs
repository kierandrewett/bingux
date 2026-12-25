//! The notifications plugin's history, as the plugins that show it read it.
//!
//! The notifications plugin owns the history. A plugin that shows what is in it (the dock's badges and cards, the switcher's
//! counts) never reads `history.json`: it asks the plugin through [`APPS_EXPORT`] and hears of changes through [`CHANGED_EVENT`]
//! (`design/shell.md`, "Notifications" says what the answer holds), and acts on a card through [`DISMISS_EXPORT`] and
//! [`INVOKE_EXPORT`]. [`follow`] is the reader's half of that exchange, so no plugin writes the order of it again.

use std::rc::Rc;

use crate::log::Say;
use gnoblin::{Host, LogLevel};

/// The export that answers the per-sender counts and newest cards, as one JSON text.
pub const APPS_EXPORT: &str = "bingux.notifications.apps";
/// The export that dismisses a card (its id), as the card's close button does.
pub const DISMISS_EXPORT: &str = "bingux.notifications.dismiss";
/// The export that clicks a card or presses one of its buttons (its id, and the button's key or `default`).
pub const INVOKE_EXPORT: &str = "bingux.notifications.invoke";
/// The event the notifications plugin emits when the answer of [`APPS_EXPORT`] has changed.
pub const CHANGED_EVENT: &str = "bingux.notifications.changed";

/// Calls `answer` with what [`APPS_EXPORT`] says, now and again after each [`CHANGED_EVENT`]. `reader` is the plugin's name in the
/// log. Both run on the plugin thread. A session without the notifications plugin has no export: `answer` is not called and
/// the reader shows no notifications.
///
/// It listens first and asks second. Events are not replayed, and the plugin emits one right after it registers the export, so a
/// reader that starts first and asks too early is answered by that event, and one that starts later finds the export.
pub fn follow(host: &Host, reader: &'static str, answer: impl Fn(&str) + 'static) {
    let ask = {
        let host = host.clone();
        Rc::new(move || match host.call_export(APPS_EXPORT, &[]) {
            Ok(text) => answer(&text),
            Err(error) => host.say(
                LogLevel::Info,
                &format!("{reader}: no per-app notifications: {error}"),
            ),
        })
    };
    let heard = Rc::clone(&ask);
    if let Err(error) = host.on_event(CHANGED_EVENT, move |_| {
        heard();
        Ok(())
    }) {
        host.say(
            LogLevel::Warn,
            &format!("{reader}: the notification events cannot be heard: {error}"),
        );
    }
    ask();
}
