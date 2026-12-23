//! What each control's tooltip says, from what the bar shows now.

use bingux_ui::desktop::TooltipDetail;

use crate::model::Model;
use crate::ui::Slot;
use bingux_shell_panes::readout;
use bingux_shell_panes::ui::Tip;

/// The tooltip of the control `slot`, or none when the control has no tooltip.
pub fn tip_for(slot: &Slot, model: &Model) -> Option<Tip> {
    match slot {
        Slot::Search | Slot::Clock => None,
        Slot::Metrics => {
            let metrics = model.metrics.peek();
            Some(Tip::new("System monitors").supporting(readout::description(
                metrics.available,
                metrics.sample.as_ref(),
            )))
        }
        Slot::Keyboard => {
            let keyboard = model.keyboard.peek();
            let name = keyboard
                .current
                .and_then(|index| keyboard.sources.get(index))
                .map(|source| source.display_name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Language unavailable".to_owned());
            Some(Tip::new(name).supporting("Super + Space to switch"))
        }
        Slot::Controls => {
            Some(Tip::new("Control centre").supporting("Quick settings and session controls"))
        }
        Slot::Bell => {
            let count = model.notifications.peek().0;
            let unread = if count == 1 {
                "1 unread notification".to_owned()
            } else {
                format!("{count} unread notifications")
            };
            Some(Tip::new("Notifications").supporting(unread))
        }
        Slot::More => Some(Tip::new("More status controls")),
        Slot::Capture => {
            let capture = model.capture.peek();
            let text = if capture.state == "finalizing" {
                "Saving screen recording"
            } else if capture.busy() && !capture.recording() {
                "Cancel capture"
            } else {
                "Stop screen recording"
            };
            Some(Tip::new(text))
        }
        Slot::Privacy(index) => {
            let privacy = model.privacy.peek();
            match index {
                0 => Some(Tip::new("Camera in use")),
                1 => {
                    let details = privacy
                        .microphone_apps
                        .iter()
                        .map(|app| TooltipDetail {
                            icon: (!app.icon.is_empty()).then(|| app.icon.clone()),
                            label: app.name.clone(),
                            value: app.detail.clone(),
                        })
                        .collect();
                    Some(Tip::new("Microphone in use").details(details))
                }
                _ => None,
            }
        }
        Slot::Tray(key) => {
            let tray = model.tray.peek();
            let name = tray
                .iter()
                .find(|item| &item.key == key)
                .map(|item| item.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Tray application".to_owned());
            Some(Tip::new(name))
        }
        // A row's words come with its hover (`Actions::row_tip`), not from the model.
        Slot::Row(_) => None,
    }
}

/// Whether the tooltip of `slot` is held back because the popup it opens is up (`shell.qml`: the metrics tooltip, a tray item's).
pub fn suppressed(slot: &Slot, model: &Model) -> bool {
    use crate::model::Panel;
    let open = model.open.peek();
    match slot {
        Slot::Metrics => open.contains(&Panel::Metrics),
        Slot::Tray(key) => {
            let tray = model.tray.peek();
            tray.iter()
                .position(|item| &item.key == key)
                .is_some_and(|index| open.contains(&Panel::Tray(index)))
        }
        _ => false,
    }
}
