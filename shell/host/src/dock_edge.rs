//! Where the dock's top edge is, for the plugins that keep clear of it.
//!
//! The QML shell read one number off the dock, `Dock.qml:446`: `dockTopFromBottom`, the distance from the bottom of the output
//! to the top of the dock's surface. The OSD and the workspace label sat above it (`dockTopFromBottom + dockPadding`), the control
//! centre, the notification centre and search kept to `max(Theme.dockExclusiveHeight, dockTopFromBottom)` (search to 0 while the
//! dock was hidden, `shell.qml:211`). A plugin that guessed the number from a setting did not move when the dock's icons grew, or
//! when the dock was turned off, so the dock publishes the number it measures and the others follow it, as the QML's bindings did:
//!
//! - **Export [`EXPORT`]** takes no arguments and answers the dock's [`Edge`] as one JSON text ([`Edge::encode`]).
//! - **Event [`CHANGED`]** takes no arguments. The dock emits it after the answer changed, and when it goes (a reload or turning
//!   the plugin off), so a reader that asks again finds no export and takes [`Edge::absent`], the QML's layout with `desktop.dock` off.
//!
//! [`Publisher`] is the dock's half and [`follow`] the reader's. Nothing polls: a reader sleeps until the event.
//!
//! The value is in logical pixels, so an output's scale does not change it. It names the output the dock is on, and applies to
//! every output, as the QML's one number did.

use std::cell::RefCell;
use std::rc::Rc;

use gnoblin::{Host, LogLevel, Subscription, Val};
use serde_json::{Value, json};

use crate::log::Say;

/// The export that answers the dock's edge.
pub const EXPORT: &str = "bingux.dock.edge";
/// The event the dock emits after the answer changed, and when the dock goes.
pub const CHANGED: &str = "bingux.dock.edge-changed";

/// `Theme.dockPadding` (`Theme.qml:214`): what the dock's window has above and below its surface, over the QML's `padding - spaceSmall`.
pub const PADDING: f64 = 8.0;
/// `Theme.dockExclusiveHeight` (`Theme.qml:215`): the room the default dock reserves, 88 and a padding on each side. The popups that
/// keep clear of the dock never keep less, and what the QML shows no dock for ([`Edge::absent`]) clears (but search).
pub const EXCLUSIVE_HEIGHT: f64 = 104.0;
/// The edge of the default dock (`dockSurface.height` 88 and the 8 under it): `Dock.qml:446` with the dock's window settled and
/// `margins.bottom` 0, which is also what it reads while `desktop.dock` is off.
pub const DEFAULT_TOP: f64 = 96.0;

/// Where the dock's top edge is.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    /// The output the dock is on (its connector); empty before it has one. A dock with no output is not shown, so an edge with
    /// an empty output is not [`visible`](Self::visible) (see [`Edge::measured`]).
    pub output: String,
    /// Logical pixels from the bottom of the output to the top of the dock's surface (`dockTopFromBottom`).
    pub top: f64,
    /// Whether the dock is shown (`dock.visible`: its first data is in, `desktop.dock` is on, and it is on an output).
    pub visible: bool,
}

impl Edge {
    /// The edge of a dock that measured `top`. `shown` is whether its first data is in and `desktop.dock` is on; with no `output`
    /// yet the dock has nowhere to be, so it is not visible, and a reader that sees a visible edge also sees the output it is on.
    pub fn measured(output: &str, top: f64, shown: bool) -> Self {
        Self {
            output: output.to_owned(),
            top,
            visible: shown && !output.is_empty(),
        }
    }

    /// What a plugin takes while no dock reports (the plugin is not loaded, has not answered yet, or has gone): the QML session
    /// with `desktop.dock` off, the only state the QML had without a dock. There `Dock` is not visible (`shell.qml:1324`,
    /// `dock.startupReady && profileSettings.dockEnabled`), and its `dockTopFromBottom` (`Dock.qml:446`) is still what it is for a
    /// settled dock of the default size: 104 high with the surface's 88 centred in it, so 96 from the bottom. Each reader's own
    /// formula then gives the QML's numbers: the cards stand 104 over the bottom (`shell.qml:334`), the popups keep 104
    /// (`shell.qml:541,574`), and search keeps nothing (`shell.qml:209`: `dock.visible ? .. : 0`). The few frames before the QML
    /// dock has started, when the slide-in has its `dockTopFromBottom` near 0, are the slide-in and not a layout, and are not
    /// followed (see [`Publisher`]: the edge it publishes is the settled one).
    pub fn absent() -> Self {
        Self {
            output: String::new(),
            top: DEFAULT_TOP,
            visible: false,
        }
    }

    /// The room a card that stands over the dock keeps under it: the OSD and the workspace label
    /// (`dockTopFromBottom + Theme.dockPadding`, `shell.qml:354-355`), shown or not.
    pub fn card_inset(&self) -> f64 {
        self.top + PADDING
    }

    /// The room a popup keeps under it: the control centre and the notification centre (`shell.qml:565,598`), whose
    /// `dockSafeInset` is never under `Theme.dockExclusiveHeight`, shown or not.
    pub fn popup_inset(&self) -> f64 {
        self.top.max(EXCLUSIVE_HEIGHT)
    }

    /// The room search keeps under its card (`shell.qml:211`): [`popup_inset`](Self::popup_inset), and none while the dock is
    /// hidden.
    pub fn search_inset(&self) -> f64 {
        if self.visible {
            self.popup_inset()
        } else {
            0.0
        }
    }

    /// The answer of [`EXPORT`].
    pub fn encode(&self) -> String {
        json!({
            "version": 1,
            "output": self.output,
            "top": self.top,
            "visible": self.visible,
        })
        .to_string()
    }

    /// The edge a text says, or `None` for a text that is not one.
    pub fn decode(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        Some(Self {
            output: value["output"].as_str()?.to_owned(),
            top: value["top"].as_f64()?,
            visible: value["visible"].as_bool()?,
        })
    }
}

/// The dock's half: it answers [`EXPORT`] with the last edge it was given and announces each change. Dropping it gives the export
/// up and announces that, so a reader falls back to [`Edge::absent`].
pub struct Publisher {
    host: Host,
    latest: Rc<RefCell<Edge>>,
    export: Option<Subscription>,
}

impl Publisher {
    /// Starts answering, with `first`, and announces it.
    ///
    /// # Errors
    ///
    /// The export was refused (the installed core predates exports).
    pub fn start(host: &Host, first: Edge) -> gnoblin::Result<Self> {
        let latest = Rc::new(RefCell::new(first));
        let answer = Rc::clone(&latest);
        let export = host.export(EXPORT, move |_| Ok(Val::Text(answer.borrow().encode())))?;
        let publisher = Self {
            host: host.clone(),
            latest,
            export: Some(export),
        };
        publisher.announce();
        Ok(publisher)
    }

    /// Tells the readers of `edge`, when it is not what they were last told.
    pub fn set(&self, edge: Edge) {
        if *self.latest.borrow() == edge {
            return;
        }
        *self.latest.borrow_mut() = edge;
        self.announce();
    }

    /// What the readers were last told.
    pub fn latest(&self) -> Edge {
        self.latest.borrow().clone()
    }

    fn announce(&self) {
        if let Err(error) = self.host.emit_event(CHANGED, &[]) {
            self.host.say(
                LogLevel::Warn,
                &format!("dock: the edge of the dock could not be announced: {error}"),
            );
        }
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        if let Some(export) = self.export.take() {
            let _ = export.unsubscribe();
        }
        // After the export is gone, so a reader that asks finds none.
        let _ = self.host.emit_event(CHANGED, &[]);
    }
}

/// The reader's half: calls `answer` with the dock's edge now and after each [`CHANGED`], on the plugin thread. With no dock
/// reporting (it is not loaded, or has gone) `answer` gets [`Edge::absent`]. `reader` is the plugin's name in the log.
///
/// It listens first and asks second. Events are not replayed: a reader that asked first could miss the change the dock announces
/// in between.
pub fn follow(host: &Host, reader: &'static str, answer: impl Fn(Edge) + 'static) {
    let ask = {
        let host = host.clone();
        Rc::new(move || {
            let edge = host
                .call_export(EXPORT, &[])
                .ok()
                .and_then(|text| Edge::decode(&text))
                .unwrap_or_else(Edge::absent);
            answer(edge);
        })
    };
    let heard = Rc::clone(&ask);
    if let Err(error) = host.on_event(CHANGED, move |_| {
        heard();
        Ok(())
    }) {
        host.say(
            LogLevel::Warn,
            &format!("{reader}: the dock's edge cannot be followed: {error}"),
        );
    }
    ask();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(top: f64, visible: bool) -> Edge {
        Edge {
            output: "DP-1".to_owned(),
            top,
            visible,
        }
    }

    #[test]
    fn the_answer_round_trips_and_a_stranger_is_refused() {
        let sent = edge(120.0, true);
        assert_eq!(Edge::decode(&sent.encode()), Some(sent));
        assert_eq!(Edge::decode("not json"), None);
        assert_eq!(Edge::decode(r#"{"top":1}"#), None);
        assert_eq!(Edge::decode("[]"), None);
    }

    #[test]
    fn no_dock_lays_out_as_the_qml_with_the_dock_off() {
        let none = Edge::absent();
        assert!(!none.visible, "`dock.visible` is false without a dock");
        // `dockTopFromBottom + dockPadding` for the cards, `Theme.dockExclusiveHeight` for the popups (`shell.qml:334,541,574`),
        // and nothing for search while the dock is not visible (`shell.qml:209`).
        assert_eq!(none.card_inset(), 104.0);
        assert_eq!(none.popup_inset(), 104.0);
        assert_eq!(none.search_inset(), 0.0);
        // And it is what a dock the user turned off publishes, as the QML's number does (`prefs.enabled` false at 96).
        assert_eq!(
            none,
            Edge {
                output: String::new(),
                top: 96.0,
                visible: false
            }
        );
    }

    #[test]
    fn each_consumer_takes_the_number_the_qml_gave_it() {
        // Icon 80: surface 112 and the gap 8 under it.
        let big = edge(120.0, true);
        assert_eq!(big.card_inset(), 128.0);
        assert_eq!(big.popup_inset(), 120.0);
        assert_eq!(big.search_inset(), 120.0);
        // Icon 32: the popups never keep less than the default dock's room, the cards follow the dock down.
        let small = edge(72.0, true);
        assert_eq!(small.card_inset(), 80.0);
        assert_eq!(small.popup_inset(), 104.0);
        assert_eq!(small.search_inset(), 104.0);
    }

    #[test]
    fn a_dock_with_no_output_is_not_visible_and_one_on_an_output_names_it() {
        let before = Edge::measured("", 96.0, true);
        assert!(!before.visible, "a dock that is on no output is not shown");
        assert_eq!(before.output, "");
        assert_eq!(before.search_inset(), 0.0);
        let on = Edge::measured("DP-1", 96.0, true);
        assert!(on.visible);
        assert_eq!(on.output, "DP-1");
        assert!(
            !Edge::measured("DP-1", 96.0, false).visible,
            "a dock that is off stays hidden on its output"
        );
    }

    #[test]
    fn a_hidden_dock_frees_search_only() {
        let hidden = edge(96.0, false);
        assert_eq!(hidden.search_inset(), 0.0);
        assert_eq!(hidden.popup_inset(), 104.0);
        assert_eq!(hidden.card_inset(), 104.0);
    }
}
