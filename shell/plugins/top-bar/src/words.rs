//! What each control's tooltip says, from what the bar shows now.

use bingux_ui::desktop::TooltipDetail;

use crate::model::{Capture, Model};
use crate::ui::Slot;
use bingux_shell_panes::ui::Tip;
use bingux_statusd_client::readout;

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
            // The QML asks for the bubble only while the selector can choose a layout (`canSelect`).
            if !keyboard.available || keyboard.sources.is_empty() || keyboard.busy {
                return None;
            }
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
        // `tooltipText` of the button (`WorkspaceWidget.qml:61`): the active workspace's number and name.
        Slot::Workspaces => {
            let rows = model.workspaces.peek();
            Some(Tip::new(match rows.iter().find(|row| row.active) {
                Some(row) => format!("Workspace {}: {}", row.number, row.name),
                None => crate::model::workspace_label(&rows),
            }))
        }
        Slot::Capture => Some(Tip::new(capture_text(&model.capture.peek()))),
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
        Slot::Workspaces => open.contains(&Panel::Workspaces),
        Slot::Tray(key) => {
            let tray = model.tray.peek();
            tray.iter()
                .position(|item| &item.key == key)
                .is_some_and(|index| open.contains(&Panel::Tray(index)))
        }
        _ => false,
    }
}

/// What the recording indicator's tooltip says (`RecordingIndicator.tooltip`): saving, cancelling a capture that is not a recording
/// yet, the trim a stop at the hovered time makes, or the plain stop.
pub fn capture_text(capture: &Capture) -> String {
    if capture.state == "finalizing" {
        "Saving screen recording".to_owned()
    } else if capture.busy() && !capture.recording() {
        "Cancel capture".to_owned()
    } else if let Some(hover) = &capture.hover {
        format!("Stop at {} \u{b7} Trim this hover and click", hover.time)
    } else {
        "Stop screen recording".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StopHover;

    fn capture(state: &str) -> Capture {
        Capture {
            state: state.to_owned(),
            clean_stop: true,
            ..Capture::default()
        }
    }

    #[test]
    fn the_stop_says_what_it_does_in_each_phase() {
        assert_eq!(capture_text(&capture("recording")), "Stop screen recording");
        assert_eq!(capture_text(&capture("countdown")), "Cancel capture");
        assert_eq!(capture_text(&capture("starting")), "Cancel capture");
        assert_eq!(
            capture_text(&capture("finalizing")),
            "Saving screen recording"
        );
    }

    #[test]
    fn a_hover_on_a_recording_offers_to_trim_at_the_time_it_came() {
        let mut recording = capture("recording");
        recording.hover = Some(StopHover {
            at_ms: 1_000,
            time: "0:07".to_owned(),
        });
        assert_eq!(
            capture_text(&recording),
            "Stop at 0:07 \u{b7} Trim this hover and click"
        );
        let mut saving = capture("finalizing");
        saving.hover = recording.hover;
        assert_eq!(
            capture_text(&saving),
            "Saving screen recording",
            "saving comes first, as in the indicator"
        );
    }
}
