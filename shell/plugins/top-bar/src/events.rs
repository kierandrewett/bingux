//! The plugin events the bar speaks with the other plugins of the shell (`design/shell.md`, "Plugin events").
//!
//! | Event                          | From         | Arguments                                                              |
//! | ------------------------------ | ------------ | ---------------------------------------------------------------------- |
//! | `bingux.panel.request`         | the bar      | panel, action (`toggle`, `open`, `close`), x, y, width, height, output |
//! | `bingux.panel.opened`          | any plugin   | panel                                                                  |
//! | `bingux.panel.closed`          | any plugin   | panel                                                                  |
//! | `bingux.notifications.count`   | notifications| the number of entries of the history                                   |
//! | `bingux.notifications.archived`| notifications| none: a toast was archived                                             |
//!
//! The rectangle is the control the panel hangs from, in global logical pixels. A plugin that owns the panel opens it under
//! the rectangle. When a panel opens, its owner emits `opened`, and every other plugin closes the popups it holds, which is
//! what the single-process QML shell did when one panel closed the others.

use bingux_ui::desktop::AnchorRect;
use gnoblin::services::Val;

pub const REQUEST: &str = "bingux.panel.request";
pub const OPENED: &str = "bingux.panel.opened";
pub const CLOSED: &str = "bingux.panel.closed";
pub const COUNT: &str = "bingux.notifications.count";
pub const ARCHIVED: &str = "bingux.notifications.archived";

/// What the bar asks of the owner of a panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Open,
    Close,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Open => "open",
            Self::Close => "close",
        }
    }
}

/// The arguments of a `bingux.panel.request`.
pub fn request(panel: &str, action: Action, anchor: AnchorRect, output: &str) -> Vec<Val> {
    vec![
        Val::Text(panel.to_owned()),
        Val::Text(action.name().to_owned()),
        Val::Double(f64::from(anchor.x)),
        Val::Double(f64::from(anchor.y)),
        Val::Double(f64::from(anchor.width)),
        Val::Double(f64::from(anchor.height)),
        Val::Text(output.to_owned()),
    ]
}

/// The panel name of a `bingux.panel.opened` or `closed`.
pub fn panel_of(args: &[Val]) -> Option<&str> {
    match args.first() {
        Some(Val::Text(name)) => Some(name),
        _ => None,
    }
}

/// The count of a `bingux.notifications.count`.
pub fn count_of(args: &[Val]) -> Option<i64> {
    match args.first() {
        Some(Val::Int(count)) => Some(*count),
        Some(Val::Uint(count)) => i64::try_from(*count).ok(),
        Some(Val::Double(count)) => Some(*count as i64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_the_panel_the_action_and_the_control() {
        let args = request(
            "notifications",
            Action::Toggle,
            AnchorRect {
                x: 1872.0,
                y: 0.0,
                width: 48.0,
                height: 32.0,
            },
            "HEADLESS-1",
        );
        assert_eq!(args.len(), 7);
        assert!(matches!(&args[0], Val::Text(text) if text == "notifications"));
        assert!(matches!(&args[1], Val::Text(text) if text == "toggle"));
        assert!(matches!(args[2], Val::Double(x) if x == 1872.0));
        assert!(matches!(&args[6], Val::Text(text) if text == "HEADLESS-1"));
    }

    #[test]
    fn counts_come_as_any_number_kind() {
        assert_eq!(count_of(&[Val::Int(4)]), Some(4));
        assert_eq!(count_of(&[Val::Uint(4)]), Some(4));
        assert_eq!(count_of(&[Val::Text("4".into())]), None);
        assert_eq!(count_of(&[]), None);
    }

    #[test]
    fn a_panel_name_is_the_first_text() {
        assert_eq!(panel_of(&[Val::Text("calendar".into())]), Some("calendar"));
        assert_eq!(panel_of(&[Val::Int(1)]), None);
    }
}
