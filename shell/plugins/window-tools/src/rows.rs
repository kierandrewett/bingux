//! The rows of the window menu (`WindowMenu.qml:103-217`).
//!
//! The entries, their order and their wording follow GNOME Shell's window menu. What is known of the window decides which rows
//! there are; this file holds no compositor and no drawing, so every case is a unit test.
//!
//! What the QML had and this has not: "Always on Visible Workspace" (`WindowMenu.qml:98`): the SDK can set a window sticky only
//! for the window that has the keyboard and never says whether one is (`design/surfaces/window-tools.md`).
//!
//! The capability flags (`WindowMenu.qml:68-101,134-136`) are [`Can`]: the tree carries none of them, so [`crate::live`] fills
//! the two a size hint answers and the rest stay allowed, as `!== false` did for a window that stated nothing.

/// What the window allows (`WindowMenu.qml` reads `minimizable`, `maximizable`, `movable`, `resizable`, `closable` and treats
/// anything but `false` as allowed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Can {
    pub minimise: bool,
    pub maximise: bool,
    pub move_: bool,
    pub resize: bool,
    pub close: bool,
}

impl Default for Can {
    fn default() -> Self {
        Self {
            minimise: true,
            maximise: true,
            move_: true,
            resize: true,
            close: true,
        }
    }
}

/// What is known of the window the menu is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub can: Can,
    pub minimised: bool,
    pub maximised: bool,
    /// The window is kept above the others.
    pub above: bool,
    /// The window's place among the workspaces (0 first), and how many there are.
    pub workspace: Option<usize>,
    pub workspaces: usize,
    /// The output the window is on, by its index in the list of outputs.
    pub output: Option<usize>,
}

/// An output's place, centre-to-centre distances decide where a window can move to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A side of the output a window can move to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Up,
    Down,
    Left,
    Right,
}

impl Side {
    fn label(self) -> &'static str {
        match self {
            Side::Up => "Move to Monitor Up",
            Side::Down => "Move to Monitor Down",
            Side::Left => "Move to Monitor Left",
            Side::Right => "Move to Monitor Right",
        }
    }
}

/// What choosing a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Minimise,
    Restore,
    Maximise,
    Move,
    Resize,
    ToggleAbove,
    /// To the workspace at this index.
    Workspace(usize),
    /// To the output at this index.
    Output(usize),
    Close,
}

/// One row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Item {
        label: &'static str,
        action: Action,
        checked: bool,
        /// A row the window does not allow is drawn disabled (`append(..., enabled, ...)` in the QML).
        enabled: bool,
    },
    Separator,
}

fn item(label: &'static str, action: Action) -> Row {
    Row::Item {
        label,
        action,
        checked: false,
        enabled: true,
    }
}

fn item_if(label: &'static str, action: Action, enabled: bool) -> Row {
    Row::Item {
        label,
        action,
        checked: false,
        enabled,
    }
}

/// The nearest other output whose centre lies in the 45 degree cone of `side` from the centre of the window's own
/// (`WindowMenu.qml:173-210`).
pub fn nearest(here: usize, outputs: &[OutputBox], side: Side) -> Option<usize> {
    let centre = |output: &OutputBox| {
        (
            output.x + output.width / 2.0,
            output.y + output.height / 2.0,
        )
    };
    let origin = centre(outputs.get(here)?);
    let mut best: Option<(usize, f64)> = None;
    for (index, output) in outputs.iter().enumerate() {
        if index == here {
            continue;
        }
        let point = centre(output);
        let (dx, dy) = (point.0 - origin.0, point.1 - origin.1);
        let (along, across) = match side {
            Side::Up => (-dy, dx),
            Side::Down => (dy, dx),
            Side::Left => (-dx, dy),
            Side::Right => (dx, dy),
        };
        if along <= 0.0 || across.abs() > along.abs() {
            continue;
        }
        let distance = dx.hypot(dy);
        if best.is_none_or(|(_, held)| distance < held) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// The rows of the menu, in order.
pub fn rows(facts: &Facts, outputs: &[OutputBox]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let separator = |rows: &mut Vec<Row>| {
        if !rows.is_empty() && rows.last() != Some(&Row::Separator) {
            rows.push(Row::Separator);
        }
    };
    if !facts.minimised {
        rows.push(item_if("Hide", Action::Minimise, facts.can.minimise));
    }
    if facts.maximised || facts.minimised {
        rows.push(item("Restore", Action::Restore));
    } else {
        rows.push(item_if("Maximize", Action::Maximise, facts.can.maximise));
    }
    if facts.can.move_ {
        rows.push(item("Move", Action::Move));
    }
    if facts.can.resize && !facts.maximised {
        rows.push(item("Resize", Action::Resize));
    }
    separator(&mut rows);
    rows.push(Row::Item {
        label: "Always on Top",
        action: Action::ToggleAbove,
        checked: facts.above,
        enabled: true,
    });
    if facts.workspaces > 1
        && let Some(current) = facts.workspace
    {
        if current > 0 {
            rows.push(item(
                "Move to Workspace Left",
                Action::Workspace(current - 1),
            ));
        }
        if current + 1 < facts.workspaces {
            rows.push(item(
                "Move to Workspace Right",
                Action::Workspace(current + 1),
            ));
        }
    }
    if let Some(here) = facts.output
        && outputs.len() > 1
    {
        for side in [Side::Up, Side::Down, Side::Left, Side::Right] {
            if let Some(target) = nearest(here, outputs, side) {
                rows.push(item(side.label(), Action::Output(target)));
            }
        }
    }
    separator(&mut rows);
    rows.push(item_if("Close", Action::Close, facts.can.close));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            can: Can::default(),
            minimised: false,
            maximised: false,
            above: false,
            workspace: Some(0),
            workspaces: 1,
            output: Some(0),
        }
    }

    fn labels(rows: &[Row]) -> Vec<&'static str> {
        rows.iter()
            .map(|row| match row {
                Row::Item { label, .. } => *label,
                Row::Separator => "-",
            })
            .collect()
    }

    fn output(x: f64, y: f64) -> OutputBox {
        OutputBox {
            x,
            y,
            width: 1920.0,
            height: 1080.0,
        }
    }

    #[test]
    fn a_plain_window_has_the_gnome_rows() {
        assert_eq!(
            labels(&rows(&facts(), &[output(0.0, 0.0)])),
            [
                "Hide",
                "Maximize",
                "Move",
                "Resize",
                "-",
                "Always on Top",
                "-",
                "Close"
            ]
        );
    }

    #[test]
    fn a_maximised_window_restores_and_has_no_resize() {
        let maximised = Facts {
            maximised: true,
            ..facts()
        };
        assert_eq!(
            labels(&rows(&maximised, &[])),
            [
                "Hide",
                "Restore",
                "Move",
                "-",
                "Always on Top",
                "-",
                "Close"
            ]
        );
    }

    #[test]
    fn a_minimised_window_has_no_hide_and_restores() {
        let hidden = Facts {
            minimised: true,
            ..facts()
        };
        let shown = labels(&rows(&hidden, &[]));
        assert_eq!(shown[0], "Restore");
        assert!(!shown.contains(&"Hide"));
    }

    #[test]
    fn always_on_top_is_checked_while_the_window_is_above() {
        let above = Facts {
            above: true,
            ..facts()
        };
        assert!(rows(&above, &[]).iter().any(|row| matches!(
            row,
            Row::Item {
                action: Action::ToggleAbove,
                checked: true,
                ..
            }
        )));
    }

    fn enabled(rows: &[Row], wanted: &str) -> Option<bool> {
        rows.iter().find_map(|row| match row {
            Row::Item { label, enabled, .. } if *label == wanted => Some(*enabled),
            _ => None,
        })
    }

    #[test]
    fn a_window_that_cannot_hide_maximise_or_close_has_those_rows_disabled() {
        let fixed = Facts {
            can: Can {
                minimise: false,
                maximise: false,
                close: false,
                ..Can::default()
            },
            ..facts()
        };
        let shown = rows(&fixed, &[]);
        assert_eq!(enabled(&shown, "Hide"), Some(false));
        assert_eq!(enabled(&shown, "Maximize"), Some(false));
        assert_eq!(enabled(&shown, "Close"), Some(false));
        assert_eq!(enabled(&shown, "Move"), Some(true));
        assert_eq!(enabled(&rows(&facts(), &[]), "Hide"), Some(true));
    }

    #[test]
    fn a_window_that_cannot_move_or_resize_has_no_such_rows() {
        let held = Facts {
            can: Can {
                move_: false,
                resize: false,
                ..Can::default()
            },
            ..facts()
        };
        let shown = labels(&rows(&held, &[]));
        assert!(!shown.contains(&"Move"));
        assert!(!shown.contains(&"Resize"));
    }

    #[test]
    fn restore_stays_enabled_for_a_window_that_cannot_maximise() {
        let hidden = Facts {
            minimised: true,
            can: Can {
                maximise: false,
                ..Can::default()
            },
            ..facts()
        };
        assert_eq!(enabled(&rows(&hidden, &[]), "Restore"), Some(true));
    }

    #[test]
    fn the_workspace_rows_follow_the_windows_place() {
        let middle = Facts {
            workspace: Some(1),
            workspaces: 3,
            ..facts()
        };
        let shown = labels(&rows(&middle, &[]));
        assert!(shown.contains(&"Move to Workspace Left"));
        assert!(shown.contains(&"Move to Workspace Right"));
        let first = Facts {
            workspace: Some(0),
            workspaces: 3,
            ..facts()
        };
        let shown = labels(&rows(&first, &[]));
        assert!(!shown.contains(&"Move to Workspace Left"));
        assert!(shown.contains(&"Move to Workspace Right"));
        let last = Facts {
            workspace: Some(2),
            workspaces: 3,
            ..facts()
        };
        assert!(!labels(&rows(&last, &[])).contains(&"Move to Workspace Right"));
    }

    #[test]
    fn one_workspace_or_an_unknown_place_has_no_workspace_rows() {
        assert!(
            !labels(&rows(&facts(), &[]))
                .iter()
                .any(|l| l.contains("Workspace"))
        );
        let unknown = Facts {
            workspace: None,
            workspaces: 3,
            ..facts()
        };
        assert!(
            !labels(&rows(&unknown, &[]))
                .iter()
                .any(|l| l.contains("Workspace"))
        );
    }

    #[test]
    fn monitor_rows_name_each_direction_that_has_a_target() {
        let outputs = [output(0.0, 0.0), output(1920.0, 0.0)];
        let shown = labels(&rows(&facts(), &outputs));
        assert!(shown.contains(&"Move to Monitor Right"));
        assert!(!shown.contains(&"Move to Monitor Left"));
        assert!(!shown.contains(&"Move to Monitor Up"));
    }

    #[test]
    fn a_monitor_outside_the_cone_is_no_target() {
        // Far to the right and a little below: right, and not down.
        let outputs = [output(0.0, 0.0), output(3840.0, 200.0)];
        assert_eq!(nearest(0, &outputs, Side::Right), Some(1));
        assert_eq!(nearest(0, &outputs, Side::Down), None);
    }

    #[test]
    fn the_nearest_monitor_in_a_direction_wins() {
        let outputs = [output(0.0, 0.0), output(3840.0, 0.0), output(1920.0, 0.0)];
        assert_eq!(nearest(0, &outputs, Side::Right), Some(2));
    }

    #[test]
    fn a_single_output_has_no_monitor_rows() {
        let shown = labels(&rows(&facts(), &[output(0.0, 0.0)]));
        assert!(!shown.iter().any(|l| l.contains("Monitor")));
    }
}
