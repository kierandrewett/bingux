//! Where things go: which controls of the right zone fit, and where a popup of the bar opens.
//!
//! Pure functions of numbers, so the rules of `shell.qml` (the overflow budget, `overflowItems`) and of `ShellPopup.qml`
//! (placement, clamping, the safe areas) are tested without a compositor or a font.

use bingux_shell_host::Rect;
use bingux_ui::style::Desk;

/// The bar's height, `Theme.barHeight`.
pub const BAR_HEIGHT: f64 = Desk::BAR_HEIGHT as f64;
/// The gap between controls, `Theme.barControlGap`.
pub const CONTROL_GAP: f64 = 2.0;
/// `Theme.gap`: the gap between the bar's edge zones and the clock's, and between a popup and its anchor and the output.
pub const GAP: f64 = Desk::GAP as f64;
/// A control that is only an icon: `Theme.barEdgeHitWidth` (the search button, More and the bell without a badge).
pub const EDGE_WIDTH: f64 = 48.0;

/// The right zone's controls, in the order the bar draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Control {
    /// The recording indicator.
    Capture,
    /// The tray.
    Tray,
    /// The privacy indicators.
    Privacy,
    /// The system metrics pill.
    Metrics,
    /// The keyboard layout selector.
    Keyboard,
    /// The More button; it takes part only when something overflowed.
    Overflow,
    /// The indicator cluster that opens Control Centre.
    Controls,
    /// The notification bell or badge.
    Notifications,
}

/// The default order of the right zone (`DesktopLayout.js:120-128`).
pub const RIGHT_ORDER: [Control; 8] = [
    Control::Capture,
    Control::Tray,
    Control::Privacy,
    Control::Metrics,
    Control::Keyboard,
    Control::Overflow,
    Control::Controls,
    Control::Notifications,
];

/// The widths of the controls of the right zone that are present now, in px. `None` is a control that is not drawn (no tray
/// icon, nothing recording).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Widths {
    pub capture: Option<f64>,
    pub tray: Option<f64>,
    pub privacy: Option<f64>,
    pub metrics: Option<f64>,
    pub keyboard: Option<f64>,
    pub controls: f64,
    pub notifications: f64,
}

impl Widths {
    fn of(&self, control: Control) -> Option<f64> {
        match control {
            Control::Capture => self.capture,
            Control::Tray => self.tray,
            Control::Privacy => self.privacy,
            Control::Metrics => self.metrics,
            Control::Keyboard => self.keyboard,
            Control::Overflow => None,
            Control::Controls => Some(self.controls),
            Control::Notifications => Some(self.notifications),
        }
    }
}

/// The room the right zone has: the output's width less the clock pill, halved, less a gap (`controlsBudget`).
pub fn controls_budget(bar_width: f64, clock_width: f64) -> f64 {
    ((bar_width - clock_width) / 2.0 - GAP).max(0.0)
}

/// What the right zone shows.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Plan {
    /// The controls drawn in the bar, in order, with the More button among them when something overflowed.
    pub shown: Vec<Control>,
    /// The controls moved into the More popup, in order.
    pub overflow: Vec<Control>,
}

/// Decides what overflows (`shell.qml` `overflowItems`): when the zone's controls and the gaps between them do not fit the
/// budget, the tray and then the metrics pill go into the More popup, one at a time, until the rest and the More button fit.
/// The recording and privacy indicators, the keyboard selector, the controls pill and the bell never move.
pub fn plan(widths: &Widths, budget: f64) -> Plan {
    let present: Vec<Control> = RIGHT_ORDER
        .iter()
        .copied()
        .filter(|control| widths.of(*control).is_some())
        .collect();
    let mut needed: f64 = present
        .iter()
        .filter_map(|control| widths.of(*control))
        .sum::<f64>()
        + present.len().saturating_sub(1) as f64 * CONTROL_GAP;
    let mut hidden = Vec::new();
    if needed > budget {
        for control in [Control::Tray, Control::Metrics] {
            if needed + EDGE_WIDTH + CONTROL_GAP <= budget {
                break;
            }
            let Some(width) = widths.of(control) else {
                continue;
            };
            hidden.push(control);
            needed -= width + CONTROL_GAP;
        }
    }
    let shown = RIGHT_ORDER
        .iter()
        .copied()
        .filter(|control| match control {
            Control::Overflow => !hidden.is_empty(),
            other => widths.of(*other).is_some() && !hidden.contains(other),
        })
        .collect();
    let overflow = RIGHT_ORDER
        .iter()
        .copied()
        .filter(|control| hidden.contains(control))
        .collect();
    Plan { shown, overflow }
}

/// How a popup lines up with the control it hangs from (`anchorAlignment`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Its right edge is the control's (the default).
    Right,
    /// It is centred on the control.
    Centre,
}

/// The room a popup keeps clear of an output's edges: the bar and its gap at the top (`popupSafeTop`), the dock's room and the
/// gap above it at the bottom (`popupDockSafeBottom`), and the gap at each side. The bottom is kept whether or not a dock is
/// shown, as the QML does.
pub const SAFE_TOP: f64 = BAR_HEIGHT + GAP;
pub const SAFE_BOTTOM: f64 = 112.0;
pub const SAFE_SIDE: f64 = GAP;

/// The tallest a popup anchored under a bar control gets: 80 % of the output's height, and what is left between the anchor and
/// the dock's room (`maximumPopupHeight`).
pub fn max_popup_height(output: Rect, anchor: Rect) -> f64 {
    let below = output.height - SAFE_BOTTOM - (anchor.bottom() - output.y + GAP);
    (output.height * 0.8).min(below).max(0.0)
}

/// Where a card of `size` goes under `anchor` on `output`, in global logical pixels (`ShellPopup.qml:59-91, 243-246`): below it
/// with the gap, lined up by `align`, kept inside the safe areas, and rounded to whole pixels.
pub fn popup_rect(output: Rect, anchor: Rect, align: Align, size: (f64, f64)) -> Rect {
    let edge = match align {
        Align::Right => anchor.right(),
        Align::Centre => anchor.x + anchor.width / 2.0,
    };
    let preferred_x =
        edge - match align {
            Align::Right => size.0,
            Align::Centre => size.0 / 2.0,
        } - output.x;
    let width = size.0.min(output.width - 2.0 * SAFE_SIDE).max(0.0);
    let height = size.1.min(max_popup_height(output, anchor));
    let x_max = (output.width - width - SAFE_SIDE).max(SAFE_SIDE);
    let x = preferred_x.clamp(SAFE_SIDE, x_max);
    let preferred_y = anchor.bottom() - output.y + GAP;
    let y_max = (output.height - SAFE_BOTTOM - height).max(SAFE_TOP);
    let y = preferred_y.clamp(SAFE_TOP, y_max);
    Rect::new(
        (output.x + x).round(),
        (output.y + y).round(),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);

    fn widths() -> Widths {
        Widths {
            capture: None,
            tray: Some(96.0),
            privacy: None,
            metrics: Some(140.0),
            keyboard: Some(51.0),
            controls: 112.0,
            notifications: 48.0,
        }
    }

    #[test]
    fn the_budget_is_half_of_what_the_clock_leaves_less_a_gap() {
        assert_eq!(controls_budget(1920.0, 149.0), 877.5);
        assert_eq!(controls_budget(100.0, 400.0), 0.0);
    }

    #[test]
    fn everything_fits_on_a_wide_bar() {
        let plan = plan(&widths(), controls_budget(1920.0, 149.0));
        assert!(plan.overflow.is_empty());
        assert_eq!(
            plan.shown,
            [
                Control::Tray,
                Control::Metrics,
                Control::Keyboard,
                Control::Controls,
                Control::Notifications
            ]
        );
    }

    #[test]
    fn the_tray_goes_first_then_the_metrics() {
        // All five need 96+140+51+112+48 and four gaps (8): 455. One short of it, the tray goes.
        let narrow = plan(&widths(), 454.0);
        assert_eq!(narrow.overflow, [Control::Tray]);
        assert_eq!(
            narrow.shown,
            [
                Control::Metrics,
                Control::Keyboard,
                Control::Overflow,
                Control::Controls,
                Control::Notifications
            ]
        );
        // Without the tray the rest is 357 and the More button needs 50: 407. One short of it, the metrics go too.
        let narrower = plan(&widths(), 406.0);
        assert_eq!(narrower.overflow, [Control::Tray, Control::Metrics]);
        assert_eq!(
            narrower.shown,
            [
                Control::Keyboard,
                Control::Overflow,
                Control::Controls,
                Control::Notifications
            ]
        );
    }

    #[test]
    fn the_notification_bell_the_cluster_and_the_keyboard_never_overflow() {
        let plan = plan(&widths(), 0.0);
        assert_eq!(plan.overflow, [Control::Tray, Control::Metrics]);
        assert!(plan.shown.contains(&Control::Keyboard));
        assert!(plan.shown.contains(&Control::Controls));
        assert!(plan.shown.contains(&Control::Notifications));
    }

    #[test]
    fn a_control_that_is_absent_is_not_hidden() {
        let mut absent = widths();
        absent.tray = None;
        let plan = plan(&absent, 300.0);
        assert_eq!(plan.overflow, [Control::Metrics]);
    }

    #[test]
    fn a_popup_hangs_8_px_under_its_control_and_lines_up_by_its_edge() {
        // The keyboard menu: 260 wide, its right edge on the selector's (x 1431..1482 on the 1920 bar).
        let anchor = Rect::new(1431.0, 0.0, 51.0, 32.0);
        let card = popup_rect(OUTPUT, anchor, Align::Right, (260.0, 160.0));
        assert_eq!(
            (card.x, card.y, card.width, card.height),
            (1222.0, 40.0, 260.0, 160.0)
        );
        // The calendar: centred on the clock pill.
        let clock = Rect::new(885.5, 0.0, 149.0, 32.0);
        let card = popup_rect(OUTPUT, clock, Align::Centre, (384.0, 641.0));
        assert_eq!(
            (card.x, card.y, card.width, card.height),
            (768.0, 40.0, 384.0, 641.0)
        );
    }

    #[test]
    fn a_popup_is_kept_8_px_from_the_sides_and_clear_of_the_dock() {
        let bell = Rect::new(1872.0, 0.0, 48.0, 32.0);
        let card = popup_rect(OUTPUT, bell, Align::Right, (400.0, 300.0));
        assert_eq!(card.right(), 1912.0);
        let left = popup_rect(
            OUTPUT,
            Rect::new(0.0, 0.0, 48.0, 32.0),
            Align::Right,
            (400.0, 300.0),
        );
        assert_eq!(left.x, 8.0);
        let tall = popup_rect(OUTPUT, bell, Align::Right, (400.0, 5000.0));
        assert_eq!(tall.height, 864.0, "80 % of the output");
        assert!(tall.bottom() <= 1080.0 - SAFE_BOTTOM + 0.5 || tall.y == SAFE_TOP);
    }

    #[test]
    fn a_popup_on_a_second_output_is_placed_in_its_own_coordinates() {
        let second = Rect::new(1920.0, 0.0, 1280.0, 720.0);
        // The control's right edge is the output's: the card keeps the 8 px gap to that side.
        let card = popup_rect(
            second,
            Rect::new(3100.0, 0.0, 100.0, 32.0),
            Align::Right,
            (300.0, 100.0),
        );
        assert_eq!((card.x, card.y), (2892.0, 40.0));
    }
}
