//! Where the card goes (`ControlCentre.qml:139-152`, `ShellPopup.qml:52-56, 243-246`).
//!
//! The card is 416 px wide, hangs under the control it opens from with its right edge on the control's, and is kept inside the
//! output: 8 px from the sides, under the bar, and above the room the dock keeps at the bottom (`dockSafeInset`, which the dock
//! publishes: `bingux_shell_host::dock_edge`).

use bingux_shell_host::Rect;
use bingux_ui::style::Desk;

/// The card's width: the content width and the padding on both sides.
pub const WIDTH: f64 = 416.0;
/// The gap to the control and to the screen edges (`Theme.gap`).
pub const GAP: f64 = Desk::GAP as f64;
/// The top of the room popups may use (`popupSafeTop`: the bar and the gap).
pub const SAFE_TOP: f64 = Desk::POPUP_SAFE_TOP as f64;

/// The card of height `wanted` that opens from `anchor` on `output`, keeping `dock` px clear at the bottom; with no anchor it sits at
/// the right under the bar (`width - popupWidth - Theme.padding`, `barHeight + gap`).
pub fn card(output: Rect, anchor: Option<Rect>, wanted: f64, dock: f64) -> Rect {
    let dock_safe_bottom = output.height - dock - GAP;
    let (preferred_x, preferred_y) = match anchor {
        Some(anchor) => (
            anchor.x - output.x + anchor.width - WIDTH,
            anchor.y - output.y + anchor.height + GAP,
        ),
        None => (output.width - WIDTH - 12.0, 32.0 + GAP),
    };
    let below = preferred_y;
    let most = (0.8 * output.height).min(dock_safe_bottom - below).max(0.0);
    let width = WIDTH.min(output.width - 2.0 * GAP);
    let height = wanted.min(most).min(output.height - 2.0 * GAP).max(0.0);
    let x = (GAP.max(preferred_x.min(output.width - width - GAP))).round();
    let y = SAFE_TOP
        .max(preferred_y.min(dock_safe_bottom - height))
        .round();
    Rect::new(output.x + x, output.y + y, width.round(), height.round())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };

    /// `Theme.dockExclusiveHeight`: the room of a dock of the default size.
    const DOCK: f64 = 104.0;

    #[test]
    fn the_card_hangs_under_the_pill_with_its_right_edges_aligned() {
        let pill = Rect::new(1800.0, 0.0, 71.0, 32.0);
        let rect = card(OUTPUT, Some(pill), 553.0, DOCK);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (1455.0, 40.0, 416.0, 553.0)
        );
    }

    #[test]
    fn a_tall_card_is_cut_to_the_room_above_the_dock() {
        let pill = Rect::new(1800.0, 0.0, 71.0, 32.0);
        let rect = card(OUTPUT, Some(pill), 2000.0, DOCK);
        assert_eq!(rect.y, 40.0);
        assert_eq!(rect.height, 864.0);
    }

    #[test]
    fn a_taller_dock_leaves_the_card_less_room() {
        let pill = Rect::new(1800.0, 0.0, 71.0, 32.0);
        // `dockSafeInset` 250: the card's foot stays 8 over the 250 the dock keeps, so 782 px of it fit below the control's 40.
        let rect = card(OUTPUT, Some(pill), 2000.0, 250.0);
        assert_eq!((rect.y, rect.height), (40.0, 782.0));
        let kept = card(OUTPUT, Some(pill), 700.0, 400.0);
        assert_eq!(kept.y + kept.height, 1080.0 - 400.0 - 8.0);
    }

    #[test]
    fn a_card_that_would_leave_the_screen_slides_back_in() {
        let pill = Rect::new(1900.0, 0.0, 40.0, 32.0);
        let rect = card(OUTPUT, Some(pill), 300.0, DOCK);
        assert_eq!(rect.x + rect.width, 1912.0);
    }

    #[test]
    fn with_no_control_the_card_sits_at_the_right_under_the_bar() {
        let rect = card(OUTPUT, None, 300.0, DOCK);
        assert_eq!((rect.x, rect.y), (1492.0, 40.0));
    }

    #[test]
    fn a_second_output_places_the_card_in_its_own_coordinates() {
        let second = Rect::new(1920.0, 0.0, 1280.0, 720.0);
        let pill = Rect::new(3100.0, 0.0, 71.0, 32.0);
        let rect = card(second, Some(pill), 300.0, DOCK);
        // The pill's right edge is at 3171, so the card's is too, inside the output (1920 + 1280 = 3200).
        assert_eq!(rect.x, 3171.0 - 416.0);
        assert_eq!(rect.y, 40.0);
    }
}
