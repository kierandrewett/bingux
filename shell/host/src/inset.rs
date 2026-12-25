//! The room a part of the desktop leaves the surfaces beside it: the remaining desktop area.
//!
//! A surface that covers part of an output (the sidebar) reserves that room with the compositor, which takes it off the area
//! windows use. Gnoblin moves no plugin surface for it ("`desks.reserve`" only shrinks the windows' area), so a bar, a dock, the
//! OSD and the toasts that should sit in what is left are told how much was covered and place themselves in the rest.
//!
//! The sidebar says it with the plugin event [`EVENT`] (output connector, left, right, top, bottom, corner; logical pixels), on
//! every frame the numbers change, and again when a plugin asks with [`REQUEST`]. A plugin that wants to follow calls
//! [`follow`] once: the host keeps the numbers for each output ([`Handle::output_insets`]) and places every surface made with
//! [`SurfaceSpec::inset`](crate::SurfaceSpec::inset) in the output less them.

use gnoblin::{Gnoblin, LogLevel, Val};

use crate::log::Say;
use crate::place::Rect;
use crate::shell::Handle;

/// The event the covering surface sends: `connector`, `left`, `right`, `top`, `bottom`, `corner`.
pub const EVENT: &str = "bingux.sidebar.inset";

/// The event a plugin sends when it starts, so the covering surface sends its numbers again.
pub const REQUEST: &str = "bingux.sidebar.request";

/// How much of an output a surface covers on each side, and the size of the rounded join where it meets the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    /// Covered at the left edge.
    pub left: u32,
    /// Covered at the right edge.
    pub right: u32,
    /// Covered at the top, below the bar.
    pub top: u32,
    /// Covered at the bottom.
    pub bottom: u32,
    /// The corner join's size: a divider along the bar stops this short of the covered side.
    pub corner: u32,
}

impl Insets {
    /// Nothing is covered.
    pub fn none(&self) -> bool {
        *self == Self::default()
    }

    /// `output` less what is covered: where a surface that keeps to the remaining area lays itself out. The top inset is
    /// not part of it: it lies under the bar, and the bar is laid out in the width alone.
    pub fn area(&self, output: Rect) -> Rect {
        let left = f64::from(self.left).min(output.width);
        let right = f64::from(self.right).min(output.width - left);
        Rect::new(
            output.x + left,
            output.y,
            (output.width - left - right).max(0.0),
            output.height,
        )
    }
}

/// The arguments of an [`EVENT`].
pub fn args(connector: &str, insets: Insets) -> Vec<Val> {
    vec![
        Val::Text(connector.to_owned()),
        Val::Uint(u64::from(insets.left)),
        Val::Uint(u64::from(insets.right)),
        Val::Uint(u64::from(insets.top)),
        Val::Uint(u64::from(insets.bottom)),
        Val::Uint(u64::from(insets.corner)),
    ]
}

fn whole(value: &Val) -> Option<u32> {
    match value {
        Val::Uint(number) => u32::try_from(*number).ok(),
        Val::Int(number) => u32::try_from(*number).ok(),
        Val::Double(number) if *number >= 0.0 => Some(number.round() as u32),
        _ => None,
    }
}

/// The output and the numbers of an [`EVENT`]'s arguments.
pub fn parse(args: &[Val]) -> Option<(String, Insets)> {
    let [Val::Text(connector), left, right, top, bottom, corner, ..] = args else {
        return None;
    };
    Some((
        connector.clone(),
        Insets {
            left: whole(left)?,
            right: whole(right)?,
            top: whole(top)?,
            bottom: whole(bottom)?,
            corner: whole(corner)?,
        },
    ))
}

/// Follows the covering surface: each [`EVENT`] sets the insets of its output on `handle`, and the surfaces made with
/// [`SurfaceSpec::inset`](crate::SurfaceSpec::inset) move into what is left. Asks for the numbers once, in case the sidebar
/// is already up. `changed` is told each report after the host has it, for a surface that draws something of it (a divider that
/// stops short of a corner join).
///
/// # Errors
///
/// The subscription was refused.
pub fn follow(
    g: &Gnoblin,
    handle: Handle,
    changed: impl Fn(&str, Insets) + 'static,
) -> gnoblin::Result<()> {
    g.host().on_event(EVENT, move |args| {
        if let Some((connector, insets)) = parse(args) {
            handle.set_output_insets(&connector, insets);
            changed(&connector, insets);
        }
        Ok(())
    })?;
    if let Err(error) = g.emit_event(REQUEST, &[]) {
        g.host().say(
            LogLevel::Warn,
            &format!("shell: the sidebar's insets were not asked for: {error}"),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_survive_the_event() {
        let insets = Insets {
            left: 0,
            right: 576,
            top: 0,
            bottom: 0,
            corner: 36,
        };
        assert_eq!(
            parse(&args("HEADLESS-1", insets)),
            Some(("HEADLESS-1".to_owned(), insets))
        );
        assert_eq!(parse(&[Val::Text("x".to_owned())]), None);
    }

    #[test]
    fn the_area_is_the_output_less_the_sides_and_never_negative() {
        let output = Rect::new(100.0, 0.0, 1920.0, 1080.0);
        let insets = Insets {
            left: 0,
            right: 576,
            ..Insets::default()
        };
        assert_eq!(
            insets.area(output),
            Rect::new(100.0, 0.0, 1344.0, 1080.0),
            "672 is the middle of what is left"
        );
        let huge = Insets {
            left: 5000,
            right: 5000,
            ..Insets::default()
        };
        assert_eq!(huge.area(output).width, 0.0);
        assert!(Insets::default().none());
    }
}
