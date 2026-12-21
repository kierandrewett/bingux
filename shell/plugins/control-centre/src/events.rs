//! The plugin events the Control Centre speaks (`design/shell.md`, "Decisions").
//!
//! | Event                  | Direction | Arguments                                                                   |
//! | ---------------------- | --------- | --------------------------------------------------------------------------- |
//! | `bingux.panel.request` | in        | panel (`controls`), action (`toggle`, `open`, `close`), x, y, width, height, output |
//! | `bingux.panel.opened`  | in, out   | panel: another panel opened, so this one closes; out when this one opened   |
//! | `bingux.panel.closed`  | out       | panel: the card is gone                                                     |

use gnoblin::services::Val;

pub const REQUEST: &str = "bingux.panel.request";
pub const OPENED: &str = "bingux.panel.opened";
pub const CLOSED: &str = "bingux.panel.closed";

/// The panel this plugin owns.
pub const PANEL: &str = "controls";

/// What the bar asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Open,
    Close,
}

/// A parsed `bingux.panel.request` for this panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub action: Action,
    /// The control the card hangs from, in global logical pixels: x, y, width, height.
    pub anchor: [f64; 4],
    pub output: String,
}

fn number(value: Option<&Val>) -> f64 {
    match value {
        Some(Val::Double(number)) => *number,
        Some(Val::Int(number)) => *number as f64,
        Some(Val::Uint(number)) => *number as f64,
        _ => 0.0,
    }
}

fn text(value: Option<&Val>) -> String {
    match value {
        Some(Val::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

/// The request in `args`, when it is for this panel.
pub fn parse(args: &[Val]) -> Option<Request> {
    if text(args.first()) != PANEL {
        return None;
    }
    let action = match text(args.get(1)).as_str() {
        "open" => Action::Open,
        "close" => Action::Close,
        _ => Action::Toggle,
    };
    Some(Request {
        action,
        anchor: [
            number(args.get(2)),
            number(args.get(3)),
            number(args.get(4)),
            number(args.get(5)),
        ],
        output: text(args.get(6)),
    })
}

/// The panel an `opened` or `closed` names.
pub fn panel_of(args: &[Val]) -> String {
    text(args.first())
}

/// The arguments of an `opened` or `closed` of this panel.
pub fn own() -> Vec<Val> {
    vec![Val::Text(PANEL.to_owned())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_for_the_controls_is_read() {
        let args = vec![
            Val::Text("controls".into()),
            Val::Text("open".into()),
            Val::Double(1800.0),
            Val::Double(0.0),
            Val::Double(60.0),
            Val::Double(32.0),
            Val::Text("HEADLESS-1".into()),
        ];
        let request = parse(&args).expect("for this panel");
        assert_eq!(request.action, Action::Open);
        assert_eq!(request.anchor, [1800.0, 0.0, 60.0, 32.0]);
        assert_eq!(request.output, "HEADLESS-1");
    }

    #[test]
    fn a_request_for_another_panel_is_not_ours() {
        assert!(parse(&[Val::Text("notifications".into())]).is_none());
    }
}
