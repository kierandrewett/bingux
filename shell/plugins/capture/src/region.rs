//! The selected region and what moves it: `CaptureTool.qml:208-213,682-684,764-797,848-871,939-969,1050-1058`.
//!
//! Everything is in logical pixels of one output, with the origin at its top left. A pointer position of the output's last
//! pixel reads as the edge (`edge_coordinate`), so a drag that ends on the border selects up to the border. The region is never
//! smaller than 2 by 2 and never leaves the output.

/// A rectangle in the output's own logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Region {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// The size of an output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// The smallest region the tool draws or accepts.
pub const LEAST: f64 = 2.0;

/// Where a handle sits along one axis of the border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The low edge (left, top).
    Low,
    /// The middle: the handle moves the other axis only.
    Mid,
    /// The high edge (right, bottom).
    High,
}

/// One of the eight handles of the border (`modelData` of the repeater: 0, .5 and 1 on each axis).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    /// Along the width.
    pub x: Side,
    /// Along the height.
    pub y: Side,
}

impl Handle {
    /// The eight handles, corners first as the QML lists them.
    pub const ALL: [Handle; 8] = [
        Handle::new(Side::Low, Side::Low),
        Handle::new(Side::High, Side::Low),
        Handle::new(Side::Low, Side::High),
        Handle::new(Side::High, Side::High),
        Handle::new(Side::Mid, Side::Low),
        Handle::new(Side::Mid, Side::High),
        Handle::new(Side::Low, Side::Mid),
        Handle::new(Side::High, Side::Mid),
    ];

    const fn new(x: Side, y: Side) -> Self {
        Self { x, y }
    }

    /// A handle on a horizontal edge (top or bottom): it moves the height only.
    pub fn horizontal_edge(self) -> bool {
        self.x == Side::Mid
    }

    /// A handle on a vertical edge (left or right).
    pub fn vertical_edge(self) -> bool {
        self.y == Side::Mid
    }

    /// A corner.
    pub fn corner(self) -> bool {
        !self.horizontal_edge() && !self.vertical_edge()
    }
}

/// `edgeCoordinate`: the pointer's last pixel is the border.
pub fn edge_coordinate(value: f64, extent: f64) -> f64 {
    if value <= 1.0 {
        0.0
    } else if value >= extent - 1.0 {
        extent
    } else {
        value
    }
}

/// What a point of the selector is on, for a region target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// A handle, by its index in [`Handle::ALL`].
    Handle(usize),
    /// The inside of the border: a press moves the region.
    Body,
    /// Anywhere else on the output: a press starts a new region.
    Outside,
}

/// The size of a handle's hit area (`CaptureTool.qml:910-918`).
pub const HANDLE_HIT: f64 = 32.0;

impl Region {
    /// A region of `x`, `y` and the size.
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// `resetRegion`: 60 % by 50 % of the output, 20 % in from the left and top, each rounded.
    pub fn initial(output: Extent) -> Self {
        Self::new(
            (output.width * 0.2).round(),
            (output.height * 0.2).round(),
            (output.width * 0.6).round(),
            (output.height * 0.5).round(),
        )
    }

    /// What `(x, y)` is on. A handle's hit area is centred on its place of the border: 32 by 32 at a corner, and along the whole
    /// edge, less 32, for an edge handle; the corners are above the edges, and the handles above the inside.
    pub fn hit(&self, x: f64, y: f64) -> Hit {
        let within = |handle: Handle| {
            let at = |side: Side, from: f64, extent: f64| match side {
                Side::Low => from,
                Side::Mid => from + extent / 2.0,
                Side::High => from + extent,
            };
            let (cx, cy) = (
                at(handle.x, self.x, self.width),
                at(handle.y, self.y, self.height),
            );
            let width = if handle.horizontal_edge() {
                (self.width - HANDLE_HIT).max(0.0)
            } else {
                HANDLE_HIT
            };
            let height = if handle.vertical_edge() {
                (self.height - HANDLE_HIT).max(0.0)
            } else {
                HANDLE_HIT
            };
            (x - cx).abs() <= width / 2.0 && (y - cy).abs() <= height / 2.0
        };
        let corners = Handle::ALL.iter().enumerate().filter(|(_, h)| h.corner());
        let edges = Handle::ALL.iter().enumerate().filter(|(_, h)| !h.corner());
        for (index, handle) in corners.chain(edges) {
            if within(*handle) {
                return Hit::Handle(index);
            }
        }
        if x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom() {
            Hit::Body
        } else {
            Hit::Outside
        }
    }

    /// The right edge.
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    /// The bottom edge.
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    /// The label under the border: `W × H`, each rounded.
    pub fn label(&self) -> String {
        format!("{} × {}", self.width.round(), self.height.round())
    }

    /// Where the size label sits relative to the selection's top edge: inside it, 12 px down, when the region is within 40 px of the
    /// top, else 36 px above.
    pub fn label_offset(&self) -> f64 {
        if self.y < 40.0 { 12.0 } else { -36.0 }
    }

    /// A press that starts a new region at `(x, y)`: the region is 2 by 2 there, held inside the output, and the origin of the drag is
    /// the pointer with the edges snapped.
    pub fn press(output: Extent, x: f64, y: f64) -> (Region, (f64, f64)) {
        let origin = (
            edge_coordinate(x, output.width),
            edge_coordinate(y, output.height),
        );
        let region = Region::new(
            origin.0.min(output.width - LEAST),
            origin.1.min(output.height - LEAST),
            LEAST,
            LEAST,
        );
        (region, origin)
    }

    /// The pointer moved to `(x, y)` with the button down since `origin`.
    pub fn draw(output: Extent, origin: (f64, f64), x: f64, y: f64) -> Region {
        let x = edge_coordinate(x, output.width);
        let y = edge_coordinate(y, output.height);
        Region::new(
            origin.0.min(x).min(output.width - LEAST),
            origin.1.min(y).min(output.height - LEAST),
            LEAST.max((x - origin.0).abs()),
            LEAST.max((y - origin.1).abs()),
        )
    }

    /// The region `initial`, grabbed at `origin` and now with the pointer at `at`: moved by the difference, held inside the output,
    /// and snapped to an edge when the pointer is on the border.
    pub fn moved(self, output: Extent, origin: (f64, f64), at: (f64, f64)) -> Region {
        let x = if at.0 <= 1.0 {
            0.0
        } else if at.0 >= output.width - 1.0 {
            output.width - self.width
        } else {
            self.x + at.0 - origin.0
        };
        let y = if at.1 <= 1.0 {
            0.0
        } else if at.1 >= output.height - 1.0 {
            output.height - self.height
        } else {
            self.y + at.1 - origin.1
        };
        Region::new(
            x.min(output.width - self.width).max(0.0),
            y.min(output.height - self.height).max(0.0),
            self.width,
            self.height,
        )
    }

    /// The region `initial`, with `handle` grabbed at `origin` and the pointer now at `at`: only the handle's own edges move.
    pub fn resized(
        self,
        output: Extent,
        handle: Handle,
        origin: (f64, f64),
        at: (f64, f64),
    ) -> Region {
        let (dx, dy) = (at.0 - origin.0, at.1 - origin.1);
        let (right, bottom) = (self.right(), self.bottom());
        let edge_x = if handle.x == Side::Low {
            self.x + dx
        } else {
            right + dx
        };
        let edge_y = if handle.y == Side::Low {
            self.y + dy
        } else {
            bottom + dy
        };
        let px = if at.0 <= 1.0 {
            0.0
        } else if at.0 >= output.width - 1.0 {
            output.width
        } else {
            edge_x
        };
        let py = if at.1 <= 1.0 {
            0.0
        } else if at.1 >= output.height - 1.0 {
            output.height
        } else {
            edge_y
        };
        let left = if handle.x == Side::Low {
            px.min(right - LEAST).max(0.0)
        } else {
            self.x
        };
        let top = if handle.y == Side::Low {
            py.min(bottom - LEAST).max(0.0)
        } else {
            self.y
        };
        let width = if handle.x == Side::High {
            LEAST.max(output.width.min(px) - left)
        } else {
            right - left
        };
        let height = if handle.y == Side::High {
            LEAST.max(output.height.min(py) - top)
        } else {
            bottom - top
        };
        Region::new(left, top, width, height)
    }

    /// An arrow key: the region moves by `delta` (1, or 10 with Shift), held inside the output.
    pub fn nudged(self, output: Extent, dx: f64, dy: f64) -> Region {
        Region::new(
            (self.x + dx).min(output.width - self.width).max(0.0),
            (self.y + dy).min(output.height - self.height).max(0.0),
            self.width,
            self.height,
        )
    }

    /// Whether a region fits the output and is whole pixels, at least 2 by 2 (`CaptureOptions.validate`).
    pub fn valid_in(&self, output: Extent) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.fract() == 0.0)
            && self.x >= 0.0
            && self.y >= 0.0
            && self.width >= LEAST
            && self.height >= LEAST
            && self.right() <= output.width
            && self.bottom() <= output.height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Extent = Extent {
        width: 1920.0,
        height: 1080.0,
    };

    #[test]
    fn the_first_region_is_384_216_1152_by_540_on_1080p() {
        let region = Region::initial(HD);
        assert_eq!(region, Region::new(384.0, 216.0, 1152.0, 540.0));
        assert_eq!(region.label(), "1152 × 540");
        assert_eq!(region.label_offset(), -36.0);
        assert_eq!(Region::new(10.0, 39.0, 5.0, 5.0).label_offset(), 12.0);
    }

    #[test]
    fn a_press_makes_a_2_by_2_region_held_inside_and_a_drag_grows_it_both_ways() {
        let (region, origin) = Region::press(HD, 1919.5, 1079.5);
        assert_eq!(origin, (1920.0, 1080.0), "the last pixel is the border");
        assert_eq!(region, Region::new(1918.0, 1078.0, 2.0, 2.0));
        let (_, origin) = Region::press(HD, 100.0, 200.0);
        assert_eq!(
            Region::draw(HD, origin, 50.0, 300.0),
            Region::new(50.0, 200.0, 50.0, 100.0)
        );
        assert_eq!(
            Region::draw(HD, origin, 100.4, 200.2),
            Region::new(100.0, 200.0, 2.0, 2.0),
            "never under 2 by 2"
        );
        assert_eq!(
            Region::draw(HD, origin, 0.5, 1079.8),
            Region::new(0.0, 200.0, 100.0, 880.0),
            "the border's last pixel is the border"
        );
    }

    #[test]
    fn a_move_keeps_the_size_stays_inside_and_snaps_to_the_border() {
        let region = Region::new(100.0, 100.0, 300.0, 200.0);
        let moved = region.moved(HD, (150.0, 150.0), (250.0, 120.0));
        assert_eq!(moved, Region::new(200.0, 70.0, 300.0, 200.0));
        let beyond = region.moved(HD, (150.0, 150.0), (1900.0, 1079.5));
        assert_eq!(beyond, Region::new(1620.0, 880.0, 300.0, 200.0));
        let origin = region.moved(HD, (150.0, 150.0), (0.5, 0.5));
        assert_eq!((origin.x, origin.y), (0.0, 0.0));
    }

    #[test]
    fn a_handle_moves_only_its_own_edges() {
        let region = Region::new(100.0, 100.0, 300.0, 200.0);
        let top_left = Handle::ALL[0];
        let grown = region.resized(HD, top_left, (100.0, 100.0), (60.0, 80.0));
        assert_eq!(grown, Region::new(60.0, 80.0, 340.0, 220.0));
        let bottom_right = Handle::ALL[3];
        let grown = region.resized(HD, bottom_right, (400.0, 300.0), (450.0, 350.0));
        assert_eq!(grown, Region::new(100.0, 100.0, 350.0, 250.0));
        let top = Handle::ALL[4];
        let moved = region.resized(HD, top, (250.0, 100.0), (900.0, 150.0));
        assert_eq!(
            moved,
            Region::new(100.0, 150.0, 300.0, 150.0),
            "an edge handle ignores the other axis"
        );
        let right = Handle::ALL[7];
        let moved = region.resized(HD, right, (400.0, 200.0), (300.0, 900.0));
        assert_eq!(moved, Region::new(100.0, 100.0, 200.0, 200.0));
    }

    #[test]
    fn a_handle_never_makes_the_region_under_2_or_leaves_the_output() {
        let region = Region::new(100.0, 100.0, 300.0, 200.0);
        let past = region.resized(HD, Handle::ALL[0], (100.0, 100.0), (900.0, 900.0));
        assert_eq!(past, Region::new(398.0, 298.0, 2.0, 2.0));
        let wide = region.resized(HD, Handle::ALL[3], (400.0, 300.0), (5000.0, 5000.0));
        assert_eq!(wide, Region::new(100.0, 100.0, 1820.0, 980.0));
        let at_border = region.resized(HD, Handle::ALL[0], (100.0, 100.0), (0.5, 0.5));
        assert_eq!(at_border, Region::new(0.0, 0.0, 400.0, 300.0));
    }

    #[test]
    fn the_arrows_nudge_by_one_or_ten_and_stop_at_the_border() {
        let region = Region::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(region.nudged(HD, -1.0, 0.0), region);
        assert_eq!(
            region.nudged(HD, 10.0, 1.0),
            Region::new(10.0, 1.0, 100.0, 100.0)
        );
        let far = Region::new(1820.0, 980.0, 100.0, 100.0);
        assert_eq!(far.nudged(HD, 10.0, 10.0), far);
    }

    #[test]
    fn a_region_is_valid_when_whole_inside_and_at_least_2_by_2() {
        assert!(Region::new(0.0, 0.0, 1920.0, 1080.0).valid_in(HD));
        assert!(!Region::new(0.0, 0.0, 1921.0, 1080.0).valid_in(HD));
        assert!(!Region::new(0.5, 0.0, 10.0, 10.0).valid_in(HD));
        assert!(!Region::new(0.0, 0.0, 1.0, 10.0).valid_in(HD));
    }

    #[test]
    fn a_handle_is_hit_over_32_px_and_an_edge_along_its_whole_line() {
        let region = Region::new(100.0, 100.0, 300.0, 200.0);
        assert_eq!(
            region.hit(100.0, 100.0),
            Hit::Handle(0),
            "the top left corner"
        );
        assert_eq!(
            region.hit(115.0, 115.0),
            Hit::Handle(0),
            "16 px each way is still the corner"
        );
        assert_eq!(region.hit(400.0, 300.0), Hit::Handle(3));
        assert_eq!(
            region.hit(250.0, 100.0),
            Hit::Handle(4),
            "the top edge, in its middle"
        );
        assert_eq!(
            region.hit(150.0, 105.0),
            Hit::Handle(4),
            "and along its line, past the marker"
        );
        assert_eq!(region.hit(100.0, 200.0), Hit::Handle(6), "the left edge");
        assert_eq!(region.hit(400.0, 250.0), Hit::Handle(7));
        assert_eq!(region.hit(250.0, 300.0), Hit::Handle(5));
        assert_eq!(region.hit(250.0, 200.0), Hit::Body);
        assert_eq!(region.hit(50.0, 50.0), Hit::Outside);
        assert_eq!(
            region.hit(250.0, 83.0),
            Hit::Outside,
            "past the edge's 16 px"
        );
        assert_eq!(
            region.hit(250.0, 120.0),
            Hit::Body,
            "20 px in is the inside"
        );
    }

    #[test]
    fn there_are_four_corners_and_four_edges() {
        assert_eq!(Handle::ALL.iter().filter(|h| h.corner()).count(), 4);
        assert_eq!(
            Handle::ALL.iter().filter(|h| h.horizontal_edge()).count(),
            2
        );
        assert_eq!(Handle::ALL.iter().filter(|h| h.vertical_edge()).count(), 2);
    }
}
