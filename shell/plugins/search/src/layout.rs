//! Where the card and its preview go, and how tall each thing in the card is (`SearchOverlay.qml:47-53`, `:950-976`,
//! `:1533-1563`).
//!
//! The QML laid the card out in a layer window as large as the area the bar and the dock leave; the plugin draws a card of its
//! own size at the same place, so it works out the same numbers from the output's size and the bar and dock heights
//! ([`Area`]). Every number in the module is a logical pixel.

use bingux_shell_host::Rect;
use bingux_ui::desktop::{AnchorRect, RowKind, input_height};

/// The room round the card: the top and bottom margin and the card's own inset.
pub const MARGIN: f64 = 16.0;
/// The gap between the field and what is under it, and between rows' 2 px.
pub const COLUMN_GAP: f64 = 4.0;
pub const ROW_GAP: f64 = 2.0;
/// The card's inset (`surface.contentPadding`).
pub const PADDING: f64 = 6.0;
/// The tallest the list of rows is, whatever room there is.
pub const LIST_MAX: f64 = 420.0;
/// The height a group header adds above its first row, and a failed row's line adds below it.
pub const HEADER: f64 = 24.0;
pub const FAILURE: f64 = 28.0;
/// The card is at most this wide, and keeps this much from the edges of a narrower area.
pub const CARD_WIDTH: f64 = 660.0;
/// The preview is at most this wide, this tall, and sits this far from the card; it goes beside the card only when this much
/// room is left to the right.
pub const PREVIEW_WIDTH: f64 = 500.0;
pub const PREVIEW_HEIGHT: f64 = 480.0;
pub const PREVIEW_GAP: f64 = 10.0;
pub const PREVIEW_BESIDE_MIN: f64 = 344.0;
/// How far the preview slides while it reveals.
pub const PREVIEW_SLIDE: f64 = 18.0;

/// The output's size and what the bar and dock take from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// The output's width and height.
    pub width: f64,
    pub height: f64,
    /// What the bar reserves at the top.
    pub bar: f64,
    /// What the dock reserves at the bottom, and what the card keeps clear of in the layer.
    pub dock: f64,
}

impl Area {
    /// The height of the layer window: the output less the bar and the dock.
    pub fn layer_height(&self) -> f64 {
        (self.height - self.bar - self.dock).max(0.0)
    }

    /// `searchUsableBottom`.
    pub fn usable_bottom(&self) -> f64 {
        (self.layer_height() - self.dock.max(0.0) - MARGIN).max(MARGIN)
    }

    /// `searchUsableHeight`.
    pub fn usable_height(&self) -> f64 {
        (self.usable_bottom() - MARGIN).max(0.0)
    }

    /// `searchListHeight`: what is left for rows under the field.
    pub fn list_height(&self) -> f64 {
        (self.usable_height() - input_height() as f64 - MARGIN).max(0.0)
    }

    /// The card's width.
    pub fn card_width(&self) -> f64 {
        (CARD_WIDTH.min(self.width - 32.0)).max(0.0)
    }

    /// The card's left edge on the output.
    pub fn card_x(&self) -> f64 {
        (self.width - self.card_width()) / 2.0
    }

    /// The card's top in the layer, for a card `height` tall.
    pub fn card_y(&self, height: f64) -> f64 {
        let wanted = self.layer_height() * 0.38 - (input_height() as f64 + MARGIN) / 2.0;
        MARGIN.max(wanted.min(self.usable_bottom() - height))
    }

    /// The card's top on the output (the layer starts under the bar).
    pub fn card_top(&self, height: f64) -> f64 {
        self.bar + self.card_y(height)
    }

    /// Whether the preview sits beside the card, given the card's right edge.
    pub fn preview_beside(&self) -> bool {
        self.width - self.card_x() - self.card_width() >= PREVIEW_BESIDE_MIN
    }

    /// The preview's width.
    pub fn preview_width(&self) -> f64 {
        if self.preview_beside() {
            PREVIEW_WIDTH.min(self.width - self.card_x() - self.card_width() - 24.0)
        } else {
            self.card_width()
        }
    }

    /// The preview's height.
    pub fn preview_height(&self) -> f64 {
        PREVIEW_HEIGHT.min(self.layer_height() - 48.0).max(0.0)
    }

    /// The preview's left edge at full reveal.
    pub fn preview_x(&self) -> f64 {
        if self.preview_beside() {
            self.card_x() + self.card_width() + PREVIEW_GAP
        } else {
            self.card_x()
        }
    }

    /// The preview's top on the output, for a card whose top in the layer is `card_y`.
    pub fn preview_top(&self, card_y: f64) -> f64 {
        let height = self.preview_height();
        self.bar + MARGIN.max(card_y.min(self.layer_height() - height - 24.0))
    }
}

/// The height of a row of `kind`, with the header above it and the failure line below it when it has them.
pub fn row_height(kind: RowKind, header: bool, failed: bool) -> f64 {
    f64::from(kind.height())
        + if header { HEADER } else { 0.0 }
        + if failed { FAILURE } else { 0.0 }
}

/// Where each row of a list is, and how tall the whole list is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    /// The top of each row's box (header included), and its height.
    pub boxes: Vec<(f64, f64)>,
    /// The height of all the rows and the gaps between them.
    pub content: f64,
}

impl Rows {
    /// The rows laid out from their heights.
    pub fn of(heights: &[f64]) -> Self {
        let mut top = 0.0;
        let mut boxes = Vec::with_capacity(heights.len());
        for (index, height) in heights.iter().enumerate() {
            if index > 0 {
                top += ROW_GAP;
            }
            boxes.push((top, *height));
            top += height;
        }
        Self {
            boxes,
            content: top,
        }
    }

    /// The row at `y` in the list's own coordinates, if one is.
    pub fn at(&self, y: f64) -> Option<usize> {
        if y < 0.0 {
            return None;
        }
        self.boxes
            .iter()
            .position(|(top, height)| y >= *top && y < top + height)
    }

    /// The offset that shows row `index` whole with the least movement from `offset`, in a list `visible` tall.
    pub fn reveal(&self, index: usize, offset: f64, visible: f64) -> f64 {
        let Some((top, height)) = self.boxes.get(index).copied() else {
            return offset;
        };
        let wanted = if top < offset {
            top
        } else if top + height > offset + visible {
            top + height - visible
        } else {
            offset
        };
        wanted.clamp(0.0, (self.content - visible).max(0.0))
    }
}

/// Where the bubble of a button of the card goes, in global logical pixels: centred under the button, 8 px below it, kept 8 px
/// inside the output (`BarTooltip.qml:88-89`). `anchor` is in the card's own pixels and `card` is where the card is.
pub fn tip_place(card: Rect, output: Rect, anchor: AnchorRect, bubble: (f32, f32)) -> (f64, f64) {
    let on_output = AnchorRect {
        x: (card.x - output.x) as f32 + anchor.x,
        y: (card.y - output.y) as f32 + anchor.y,
        width: anchor.width,
        height: anchor.height,
    };
    let (x, y) = on_output.tooltip_position(bubble, (output.width as f32, output.height as f32));
    (output.x + f64::from(x), output.y + f64::from(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bubble_hangs_8_px_under_the_button_and_stays_in_the_output() {
        let output = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let card = Rect::new(630.0, 300.0, 660.0, 64.0);
        let button = AnchorRect {
            x: 620.0,
            y: 16.0,
            width: 32.0,
            height: 32.0,
        };
        let at = tip_place(card, output, button, (240.0, 36.0));
        assert_eq!(at, (630.0 + 636.0 - 120.0, 300.0 + 48.0 + 8.0));
        let low = Rect::new(630.0, 1060.0, 660.0, 64.0);
        assert_eq!(
            tip_place(low, output, button, (240.0, 36.0)).1,
            1080.0 - 36.0 - 8.0
        );
    }

    /// The 1920x1080 reference: a bar of 32 and a dock of 104.
    fn reference() -> Area {
        Area {
            width: 1920.0,
            height: 1080.0,
            bar: 32.0,
            dock: 104.0,
        }
    }

    #[test]
    fn the_reference_numbers_are_the_qml_s() {
        let area = reference();
        assert_eq!(area.layer_height(), 944.0);
        assert_eq!(area.usable_bottom(), 824.0);
        assert_eq!(area.usable_height(), 808.0);
        assert_eq!(area.list_height(), 740.0);
        assert_eq!(area.card_width(), 660.0);
        assert_eq!(area.card_x(), 630.0);
    }

    #[test]
    fn the_card_sits_above_the_middle_and_moves_up_only_when_it_would_leave_the_area() {
        let area = reference();
        // 0.38 x 944 - 34 = 324.72
        assert!((area.card_y(64.0) - 324.72).abs() < 1e-6);
        assert!(
            (area.card_top(64.0) - 356.72).abs() < 1e-6,
            "32 px of bar above"
        );
        assert!((area.card_y(488.0) - 324.72).abs() < 1e-6);
        // A card that would end under 824 is lifted to end there.
        assert_eq!(area.card_y(600.0), 224.0);
    }

    #[test]
    fn a_narrow_area_shrinks_the_card_and_never_pushes_it_under_the_margin() {
        let narrow = Area {
            width: 500.0,
            height: 400.0,
            bar: 32.0,
            dock: 104.0,
        };
        assert_eq!(narrow.card_width(), 468.0);
        assert_eq!(narrow.card_y(2000.0), MARGIN);
    }

    #[test]
    fn the_preview_goes_beside_the_card_when_344_px_are_left_and_over_it_otherwise() {
        let area = reference();
        assert!(area.preview_beside());
        assert_eq!(area.preview_width(), 500.0);
        assert_eq!(area.preview_x(), 1300.0);
        assert_eq!(area.preview_height(), 480.0);
        let narrow = Area {
            width: 900.0,
            ..area
        };
        assert!(
            !narrow.preview_beside(),
            "{} left",
            900.0 - narrow.card_x() - narrow.card_width()
        );
        assert_eq!(narrow.preview_width(), narrow.card_width());
        assert_eq!(narrow.preview_x(), narrow.card_x());
    }

    #[test]
    fn the_preview_follows_the_card_s_top_and_stays_in_the_area() {
        let area = reference();
        assert_eq!(area.preview_top(324.72), 32.0 + 324.72);
        assert_eq!(area.preview_top(900.0), 32.0 + (944.0 - 480.0 - 24.0));
    }

    #[test]
    fn rows_are_two_apart_and_the_list_scrolls_to_a_row() {
        let rows = Rows::of(&[74.0, 50.0, 50.0, 88.0]);
        assert_eq!(rows.boxes[1], (76.0, 50.0));
        assert_eq!(rows.content, 74.0 + 2.0 + 50.0 + 2.0 + 50.0 + 2.0 + 88.0);
        assert_eq!(rows.at(75.0), None, "the gap");
        assert_eq!(rows.at(80.0), Some(1));
        assert_eq!(rows.reveal(3, 0.0, 100.0), rows.content - 100.0);
        assert_eq!(rows.reveal(0, 120.0, 100.0), 0.0);
        assert_eq!(rows.reveal(1, 0.0, 200.0), 0.0, "already in view");
    }
}
