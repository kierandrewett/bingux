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

/// The count of a `bingux.notifications.count`.
pub fn count_of(args: &[Val]) -> Option<i64> {
    match args.first() {
        Some(Val::Int(count)) => Some(*count),
        Some(Val::Uint(count)) => i64::try_from(*count).ok(),
        Some(Val::Double(count)) => Some(*count as i64),
        _ => None,
    }
}

/// The panels the bar owns and `top-bar::panel` reaches: what a script can open without a pointer.
pub const OWN_PANELS: [&str; 3] = ["calendar", "metrics", "keyboard"];

/// The state `top-bar::panel PANEL ACTION` asks for, given whether the panel is `open`: `Some(true)` is open, `Some(false)` is closed and
/// `None` is only a look (`status`). The words are the QML's `shell.panel` (`open`, `close`, `toggle`, `status`).
///
/// # Errors
///
/// The action is not one of the four.
pub fn wanted(action: &str, open: bool) -> Result<Option<bool>, String> {
    match action {
        "open" => Ok(Some(true)),
        "close" => Ok(Some(false)),
        "toggle" | "" => Ok(Some(!open)),
        "status" => Ok(None),
        other => Err(format!("Unknown panel action: {other}")),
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
    fn a_panel_action_names_the_state_it_wants() {
        assert_eq!(wanted("open", true), Ok(Some(true)));
        assert_eq!(wanted("open", false), Ok(Some(true)));
        assert_eq!(wanted("close", true), Ok(Some(false)));
        assert_eq!(wanted("toggle", true), Ok(Some(false)));
        assert_eq!(wanted("toggle", false), Ok(Some(true)));
        assert_eq!(wanted("", false), Ok(Some(true)));
        assert_eq!(wanted("status", true), Ok(None));
        assert_eq!(
            wanted("jump", true),
            Err("Unknown panel action: jump".to_owned())
        );
    }
}
