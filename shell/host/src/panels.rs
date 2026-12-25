//! The panel events the plugins of the shell speak with each other, in one place (`design/shell.md`, "Decisions").
//!
//! A plugin that shows a popup or a surface the person asks for (a menu, a card, the window strip) owns it. When it opens, it
//! says so with [`opened`]; every other plugin that holds a popup of its own hears [`OPENED`] through [`listen`] and puts the
//! popup away, so only one panel is up at a time (the old `closePanelsExcept`). A plugin whose panel has a control that shows
//! it as selected (the top bar's) also says [`closed`].
//!
//! A popup is closed from here by the plugin's own turn, not by the event handler's: a content cannot be reached from a
//! handler, so it holds a [`Dismissal`] and looks at it each turn.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gnoblin::{Host, LogLevel, Val};

use crate::Waker;
use crate::log::Say;

/// A control that owns no panel asks for one: panel, action (`toggle`, `open` or `close`), the control's rectangle (x, y, width,
/// height) in global logical pixels and the output's connector.
pub const REQUEST: &str = "bingux.panel.request";
/// A plugin's panel opened; the argument is the panel's name. Every other plugin closes the popups it holds.
pub const OPENED: &str = "bingux.panel.opened";
/// A plugin's panel closed; the argument is the panel's name.
pub const CLOSED: &str = "bingux.panel.closed";

/// The panel a `bingux.panel.opened` or `closed` names.
pub fn panel_of(args: &[Val]) -> Option<&str> {
    match args.first() {
        Some(Val::Text(name)) => Some(name),
        _ => None,
    }
}

fn announce(host: &Host, event: &str, panel: &str) {
    if let Err(error) = host.emit_event(event, &[Val::Text(panel.to_owned())]) {
        host.say(
            LogLevel::Warn,
            &format!("panels: `{event}` for `{panel}` was not sent: {error}"),
        );
    }
}

/// Says the panel `panel` of this plugin opened: every other plugin puts its popups away.
pub fn opened(host: &Host, panel: &str) {
    announce(host, OPENED, panel);
}

/// Says the panel `panel` of this plugin closed.
pub fn closed(host: &Host, panel: &str) {
    announce(host, CLOSED, panel);
}

/// Calls `on_other` with the name of each panel that opens and is not this plugin's own (`is_own` says which names are). Runs
/// on the plugin thread. `reader` is the plugin's name in the log.
pub fn listen(
    host: &Host,
    reader: &'static str,
    is_own: impl Fn(&str) -> bool + 'static,
    on_other: impl Fn(&str) + 'static,
) {
    let heard = host.on_event(OPENED, move |args| {
        if let Some(panel) = panel_of(args)
            && !is_own(panel)
        {
            on_other(panel);
        }
        Ok(())
    });
    if let Err(error) = heard {
        host.say(
            LogLevel::Warn,
            &format!("{reader}: the panel events cannot be heard: {error}"),
        );
    }
}

/// The panel the capture selector is (`bingux.panel.opened` and `closed` name it).
pub const CAPTURE_PANEL: &str = "capture";

/// Calls `changed(true)` when the panel `panel` opens and `changed(false)` when it closes, whoever's it is: a plugin that
/// puts itself away while another panel is up (the sidebar and the toasts while the capture selector is open, as the QML's
/// `inputSuspended`). Runs on the plugin thread. `reader` is the plugin's name in the log.
pub fn follow(
    host: &Host,
    reader: &'static str,
    panel: &'static str,
    changed: impl Fn(bool) + 'static,
) {
    let changed = Rc::new(changed);
    for (event, opened) in [(OPENED, true), (CLOSED, false)] {
        let changed = Rc::clone(&changed);
        let heard = host.on_event(event, move |args| {
            if panel_of(args) == Some(panel) {
                changed(opened);
            }
            Ok(())
        });
        if let Err(error) = heard {
            host.say(
                LogLevel::Warn,
                &format!("{reader}: the `{panel}` panel's events cannot be heard: {error}"),
            );
        }
    }
}

/// A content's ask that the popups it opened go away, made by an event handler that cannot reach the content.
pub struct Dismissal {
    asked: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

impl Dismissal {
    fn new() -> Self {
        Self {
            asked: Cell::new(false),
            waker: RefCell::new(None),
        }
    }

    /// The host's waker for the content, so an ask makes the content take a turn.
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.borrow_mut() = Some(waker);
    }

    /// Whether an ask is waiting: the content has a turn due.
    pub fn pending(&self) -> bool {
        self.asked.get()
    }

    /// Takes the ask: true if the popups are to go.
    pub fn take(&self) -> bool {
        self.asked.replace(false)
    }

    fn ask(&self) {
        self.asked.set(true);
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }
}

/// Every [`Dismissal`] of a plugin, so one call reaches the content of each output.
#[derive(Clone, Default)]
pub struct Dismissals {
    all: Rc<RefCell<Vec<Weak<Dismissal>>>>,
}

impl Dismissals {
    /// A dismissal for a content; it is forgotten when the content drops it.
    pub fn register(&self) -> Rc<Dismissal> {
        let made = Rc::new(Dismissal::new());
        let mut all = self.all.borrow_mut();
        all.retain(|one| one.strong_count() > 0);
        all.push(Rc::downgrade(&made));
        made
    }

    /// Asks every content to put its popups away.
    pub fn ask(&self) {
        let all: Vec<Rc<Dismissal>> = self.all.borrow().iter().filter_map(Weak::upgrade).collect();
        for one in all {
            one.ask();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_reaches_every_registered_content_once() {
        let all = Dismissals::default();
        let (a, b) = (all.register(), all.register());
        assert!(!a.pending());
        all.ask();
        assert!(a.pending() && b.pending());
        assert!(a.take());
        assert!(!a.take(), "an ask is taken once");
        assert!(b.take());
    }

    #[test]
    fn a_content_that_is_gone_is_not_asked() {
        let all = Dismissals::default();
        let gone = all.register();
        let kept = all.register();
        drop(gone);
        all.ask();
        assert!(kept.take());
        assert_eq!(all.all.borrow().len(), 2, "pruned at the next register");
        let _ = all.register();
        assert_eq!(all.all.borrow().len(), 2);
    }

    #[test]
    fn the_panel_is_the_first_text_argument() {
        assert_eq!(panel_of(&[Val::Text("search".to_owned())]), Some("search"));
        assert_eq!(panel_of(&[Val::Int(1)]), None);
        assert_eq!(panel_of(&[]), None);
    }
}
