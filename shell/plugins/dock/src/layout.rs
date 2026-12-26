//! The dock's geometry (`Dock.qml:44-58, 820-840, 968-979, 1966-2056`), in logical pixels.
//!
//! Everything is a function of a handful of numbers, so the tests read the QML's own figures back: an icon of 56 is a tile of 72,
//! a surface of 88 and a window of 104.

use bingux_shell_host::dock_edge;
use bingux_ui::style::Desk;

/// The dock's sizes for one icon size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// The icon's size: `desktop.dock_size`, shrunk when the row would not fit.
    pub icon: f64,
}

/// The gap between tiles (`Theme.spaceSmall`).
pub const SPACING: f64 = 4.0;
/// The gap between the pinned and the running section (`Theme.padding`), and the room the surface keeps from the output's sides.
pub const PADDING: f64 = 12.0;
/// The room above and below the surface in the window (`Theme.dockPadding`), twice.
pub const DOCK_PADDING: f64 = Desk::DOCK_PADDING as f64;
/// The room the default popup clamp keeps for the dock under a card (`Theme.dockExclusiveHeight`, `ShellPopup.qml:53`): the 88 px
/// dock and its padding, whatever the dock's own size is. The host owns the figure, which every plugin that clears the dock reads.
pub const POPUP_DOCK_SAFE: f64 = dock_edge::EXCLUSIVE_HEIGHT;
/// The smallest icon the dock shrinks to.
pub const MINIMUM_ICON: f64 = 32.0;
/// The corner radius of the surface (`Theme.shellRadius`).
pub const SURFACE_RADIUS: f64 = Desk::SHELL_RADIUS as f64;
/// How many pixels a drag has to move before it is one (`Dock.qml:2373`).
pub const DRAG_THRESHOLD: f64 = 8.0;

impl Metrics {
    pub fn new(icon: f64) -> Self {
        Self { icon }
    }

    /// The tile: icon and 8 px on every side (`itemSize`).
    pub fn item(&self) -> f64 {
        self.icon + 16.0
    }

    /// The visible surface's height (`dockSurface.height`).
    pub fn surface_height(&self) -> f64 {
        self.item() + 16.0
    }

    /// The window the QML's dock layer had, and the room the dock reserves (`implicitHeight`, `exclusiveZone`).
    pub fn window_height(&self) -> f64 {
        self.item() + 16.0 + DOCK_PADDING * 2.0
    }

    /// The room between the surface and the output's bottom: the window's spare height, shared above and below.
    pub fn bottom_gap(&self) -> f64 {
        (self.window_height() - self.surface_height()) / 2.0
    }

    /// The room between the surface's edge and the tiles (`itemPadding`).
    pub fn item_padding(&self) -> f64 {
        ((self.surface_height() - self.item()) / 2.0).max(0.0)
    }

    /// The corner radius of a tile's plate: the surface's radius inset by the padding (`Theme.insetRadius`).
    pub fn plate_radius(&self) -> f64 {
        (SURFACE_RADIUS - self.item_padding()).max(0.0)
    }

    /// How far the surface is below its place while the dock slides in (`enterOffset`).
    pub fn enter_offset(&self) -> f64 {
        (self.window_height() + self.item() + 16.0) / 2.0
    }
}

/// The icon size for a row of `count` tiles in an output `width` wide (`iconSizeForWidth`): the preference is a ceiling, reduced
/// only when the whole row cannot fit, and never below 32.
pub fn icon_size_for_width(width: f64, count: usize, pinned: usize, preferred: f64) -> f64 {
    if count < 1 || width <= 0.0 {
        return preferred;
    }
    let count_f = count as f64;
    let fixed = (count - 1) as f64 * SPACING
        + if pinned > 0 && pinned < count {
            PADDING
        } else {
            0.0
        }
        + 16.0;
    let available = width - PADDING * 2.0 - fixed;
    MINIMUM_ICON.max(preferred.min((available / count_f - 16.0).floor()))
}

/// Where tile `index` of `count` sits along the row when no tile is mid-transition (`slotPosition`).
pub fn slot_position(index: usize, pinned: usize, count: usize, item: f64) -> f64 {
    let gap = if pinned > 0 && pinned < count && index >= pinned {
        PADDING
    } else {
        0.0
    };
    index as f64 * (item + SPACING) + gap
}

/// The slot nearest to where the dragged tile (at `source`) is after being moved `offset` along the row (`dragDestination`). A tile
/// that is no desktop entry stays in its section: it cannot become a pin.
pub fn drag_destination(
    source: usize,
    offset: f64,
    pinned: usize,
    count: usize,
    item: f64,
    has_entry: bool,
) -> usize {
    let position = slot_position(source, pinned, count, item) + offset;
    let mut destination = source;
    let mut distance = f64::INFINITY;
    for index in 0..count {
        let candidate = (position - slot_position(index, pinned, count, item)).abs();
        if candidate < distance {
            distance = candidate;
            destination = index;
        }
    }
    if has_entry {
        destination
    } else {
        section_destination(source, destination, pinned, count)
    }
}

/// `destination` held inside the section of the tile at `source` (`sectionDestination`).
pub fn section_destination(
    source: usize,
    destination: usize,
    pinned: usize,
    count: usize,
) -> usize {
    let (first, last) = if source < pinned {
        (0, pinned.saturating_sub(1))
    } else {
        (pinned, count.saturating_sub(1))
    };
    destination.clamp(first, last.max(first))
}

/// How far tile `index` is moved while another is dragged to `preview` (`liveReorderShift`): the others make room at the slot the
/// dragged one would land in.
pub fn reorder_shift(
    index: usize,
    moving: usize,
    preview: usize,
    pinned: usize,
    preview_pinned: usize,
    count: usize,
    item: f64,
) -> f64 {
    if index == moving {
        return 0.0;
    }
    let mut destination = index;
    if moving < preview && index > moving && index <= preview {
        destination -= 1;
    }
    if moving > preview && index >= preview && index < moving {
        destination += 1;
    }
    slot_position(destination, preview_pinned, count, item)
        - slot_position(index, pinned, count, item)
}

/// A tile's place in the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    /// The left edge of the tile's slot, from the row's start.
    pub x: f64,
    /// The slot's width: `item * progress`.
    pub width: f64,
}

/// The row of tiles: each slot and the totals (`dockRow`).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub slots: Vec<Slot>,
    /// The row's width, the gap between the sections included.
    pub width: f64,
    /// How present both sections are, 0 to 1: the divider's opacity and the gap's size follow it.
    pub section_presence: f64,
    /// The gap between the sections: 12 times the presence.
    pub section_gap: f64,
    /// The summed widths of the pinned tiles.
    pub pinned_width: f64,
}

/// Lays `progress.len()` tiles out. `progress[i]` is how far tile `i` has come in (1 when settled, 0 when gone); `pinned` is how many
/// of the first tiles are in the pinned section.
pub fn row(progress: &[f64], pinned: usize, item: f64) -> Row {
    let (mut pinned_width, mut running_width) = (0.0, 0.0);
    for (index, progress) in progress.iter().enumerate() {
        if index < pinned {
            pinned_width += progress * item;
        } else {
            running_width += progress * item;
        }
    }
    let presence = (pinned_width / item).min(running_width / item).min(1.0);
    let gap = PADDING * presence;
    let mut slots = Vec::with_capacity(progress.len());
    let mut x = 0.0;
    for (index, progress) in progress.iter().enumerate() {
        let width = item * progress;
        slots.push(Slot { x, width });
        x += width + SPACING;
        if pinned > 0 && index + 1 == pinned {
            x += gap;
        }
    }
    let width = if progress.is_empty() {
        0.0
    } else {
        x - SPACING
    };
    Row {
        slots,
        width,
        section_presence: presence,
        section_gap: gap,
        pinned_width,
    }
}

/// Where the divider's centre is, from the row's start (`dockSectionDivider`): at the end of the pinned tiles, half a gap on.
/// `pinned` is how many tiles the pinned section has, or would have if the dragged tile were dropped now; `pinned_width` is their
/// summed widths, which while a tile is dragged is `pinned * item`.
pub fn divider_x(pinned_width: f64, pinned: usize, section_gap: f64) -> f64 {
    pinned_width + pinned.saturating_sub(1) as f64 * SPACING + (section_gap + SPACING) / 2.0
}

/// How the dock is placed along the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    Centre,
    Right,
}

impl Alignment {
    /// The value of `desktop.dock_alignment`; anything else is the middle.
    pub fn parse(name: &str) -> Self {
        match name {
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Centre,
        }
    }
}

/// The surface's width and where its left edge is, on an output `output` wide (`dockSurface.width`, `.x`).
///
/// `minimum` is the least the surface is, which is 0 except while the desktop is being edited.
pub fn surface_extent(
    output: f64,
    row_width: f64,
    item_padding: f64,
    minimum: f64,
    alignment: Alignment,
) -> (f64, f64) {
    let width = (output - PADDING * 2.0).min(minimum.max(row_width + item_padding * 2.0));
    let x = match alignment {
        Alignment::Left => PADDING,
        Alignment::Right => output - width - PADDING,
        Alignment::Centre => (output - width) / 2.0,
    };
    (width, x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_icon_gives_the_sizes_of_the_reference() {
        let metrics = Metrics::new(56.0);
        assert_eq!(metrics.item(), 72.0);
        assert_eq!(metrics.surface_height(), 88.0);
        assert_eq!(metrics.window_height(), 104.0);
        assert_eq!(metrics.bottom_gap(), 8.0);
        assert_eq!(metrics.item_padding(), 8.0);
        assert_eq!(metrics.plate_radius(), 16.0);
        assert_eq!(metrics.enter_offset(), 96.0);
    }

    #[test]
    fn the_smallest_and_largest_icons_give_their_sizes() {
        assert_eq!(Metrics::new(32.0).window_height(), 80.0);
        assert_eq!(Metrics::new(32.0).surface_height(), 64.0);
        assert_eq!(Metrics::new(80.0).window_height(), 128.0);
        assert_eq!(Metrics::new(80.0).surface_height(), 112.0);
    }

    #[test]
    fn six_tiles_make_a_surface_468_wide_and_eight_with_two_sections_632() {
        let item = 72.0;
        let six = row(&[1.0; 6], 6, item);
        let (width, x) = surface_extent(1920.0, six.width, 8.0, 0.0, Alignment::Centre);
        assert_eq!(width, 468.0);
        assert_eq!(x, 726.0);
        let eight = row(&[1.0; 8], 6, item);
        assert_eq!(eight.section_gap, 12.0);
        let (width, x) = surface_extent(1920.0, eight.width, 8.0, 0.0, Alignment::Centre);
        assert_eq!(width, 632.0);
        assert_eq!(x, 644.0);
    }

    #[test]
    fn the_dock_sits_12_px_from_the_side_it_is_aligned_to() {
        let (width, left) = surface_extent(1920.0, 452.0, 8.0, 0.0, Alignment::Left);
        assert_eq!((width, left), (468.0, 12.0));
        let (_, right) = surface_extent(1920.0, 452.0, 8.0, 0.0, Alignment::Right);
        assert_eq!(right, 1920.0 - 468.0 - 12.0);
    }

    #[test]
    fn a_surface_is_never_wider_than_the_output_less_12_each_side() {
        let (width, _) = surface_extent(400.0, 2000.0, 8.0, 0.0, Alignment::Centre);
        assert_eq!(width, 376.0);
    }

    #[test]
    fn the_icon_shrinks_only_when_the_row_does_not_fit_and_stops_at_32() {
        assert_eq!(icon_size_for_width(1920.0, 8, 6, 56.0), 56.0);
        // 20 tiles still fit at 56.
        assert_eq!(icon_size_for_width(1920.0, 20, 10, 56.0), 56.0);
        // 30 tiles: (1920 - 24 - 29*4 - 12 - 16) / 30 - 16 = 42.4 -> 42.
        assert_eq!(icon_size_for_width(1920.0, 30, 10, 56.0), 42.0);
        assert_eq!(icon_size_for_width(1920.0, 80, 10, 56.0), 32.0);
        // No tiles or no width: the preference.
        assert_eq!(icon_size_for_width(1920.0, 0, 0, 56.0), 56.0);
        assert_eq!(icon_size_for_width(0.0, 5, 0, 56.0), 56.0);
    }

    #[test]
    fn the_gap_between_sections_is_in_the_slot_positions() {
        assert_eq!(slot_position(0, 2, 4, 72.0), 0.0);
        assert_eq!(slot_position(1, 2, 4, 72.0), 76.0);
        assert_eq!(slot_position(2, 2, 4, 72.0), 2.0 * 76.0 + 12.0);
        // One section only: no gap.
        assert_eq!(slot_position(2, 0, 4, 72.0), 152.0);
        assert_eq!(slot_position(2, 4, 4, 72.0), 152.0);
    }

    #[test]
    fn a_drag_lands_on_the_nearest_slot_and_a_tile_with_no_entry_stays_in_its_section() {
        // Four tiles, two pinned; the tile at 0 is dragged 170 px to the right: nearest slot is 2 (at 164).
        assert_eq!(drag_destination(0, 170.0, 2, 4, 72.0, true), 2);
        // Without a launcher it stops at the end of the pinned section.
        assert_eq!(drag_destination(0, 170.0, 2, 4, 72.0, false), 1);
        // Dragged left of the row: the first.
        assert_eq!(drag_destination(3, -1000.0, 2, 4, 72.0, true), 0);
        assert_eq!(drag_destination(3, -1000.0, 2, 4, 72.0, false), 2);
    }

    #[test]
    fn the_other_tiles_make_room_at_the_preview_slot() {
        let item = 72.0;
        // Tile 0 of 4 (no sections) is moving to slot 2: tiles 1 and 2 slide left by one slot.
        assert_eq!(reorder_shift(1, 0, 2, 0, 0, 4, item), -76.0);
        assert_eq!(reorder_shift(2, 0, 2, 0, 0, 4, item), -76.0);
        assert_eq!(reorder_shift(3, 0, 2, 0, 0, 4, item), 0.0);
        // Tile 3 moving to slot 1: tiles 1 and 2 slide right.
        assert_eq!(reorder_shift(1, 3, 1, 0, 0, 4, item), 76.0);
        assert_eq!(reorder_shift(2, 3, 1, 0, 0, 4, item), 76.0);
        assert_eq!(reorder_shift(0, 3, 1, 0, 0, 4, item), 0.0);
        // The moving tile itself is not shifted.
        assert_eq!(reorder_shift(3, 3, 1, 0, 0, 4, item), 0.0);
    }

    #[test]
    fn a_tile_coming_in_takes_a_share_of_the_row_and_the_gap_follows_the_sections() {
        let item = 72.0;
        // The running section is half in: the gap is half of 12.
        let half = row(&[1.0, 0.5], 1, item);
        assert_eq!(half.section_presence, 0.5);
        assert_eq!(half.section_gap, 6.0);
        assert_eq!(half.slots[1].width, 36.0);
        assert_eq!(half.slots[1].x, 72.0 + 4.0 + 6.0);
        assert_eq!(half.width, 72.0 + 4.0 + 6.0 + 36.0);
        // One section only: no gap and no divider.
        let one = row(&[1.0, 1.0], 2, item);
        assert_eq!(one.section_presence, 0.0);
        assert_eq!(one.width, 148.0);
    }

    #[test]
    fn the_divider_sits_half_a_gap_after_the_pinned_tiles() {
        let item = 72.0;
        let both = row(&[1.0; 8], 6, item);
        // 6 tiles and 5 gaps of 4, then half of 12 + 4.
        assert_eq!(
            divider_x(both.pinned_width, 6, both.section_gap),
            432.0 + 20.0 + 8.0
        );
    }
}
