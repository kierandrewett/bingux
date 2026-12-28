//! Where things go: surfaces by anchor, edge and margin; popups by the rectangle they open from; pictures by scale.
//!
//! Every function is pure, so the rules (and the ways they fail) are tested without a compositor.

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    /// A rectangle.
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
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

    /// Whether the point is inside (the right and bottom edges are outside).
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

/// One side of an output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    /// The top.
    Top,
    /// The right.
    Right,
    /// The bottom.
    Bottom,
    /// The left.
    Left,
}

/// The edges a surface sticks to. A surface anchored to opposite edges stretches between them; one anchored to none is
/// centred.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchor {
    /// Sticks to the top edge.
    pub top: bool,
    /// Sticks to the right edge.
    pub right: bool,
    /// Sticks to the bottom edge.
    pub bottom: bool,
    /// Sticks to the left edge.
    pub left: bool,
}

impl Anchor {
    /// Anchored to no edge: centred.
    pub const CENTRE: Self = Self {
        top: false,
        right: false,
        bottom: false,
        left: false,
    };
    /// The top edge, stretched across.
    pub const TOP_BAR: Self = Self {
        top: true,
        right: true,
        bottom: false,
        left: true,
    };
    /// The bottom edge, stretched across.
    pub const BOTTOM_BAR: Self = Self {
        top: false,
        right: true,
        bottom: true,
        left: true,
    };
    /// Centred on the bottom edge (a dock).
    pub const BOTTOM: Self = Self {
        top: false,
        right: false,
        bottom: true,
        left: false,
    };
    /// The top right corner.
    pub const TOP_RIGHT: Self = Self {
        top: true,
        right: true,
        bottom: false,
        left: false,
    };

    /// Whether the surface is anchored to `edge`.
    pub fn has(&self, edge: Edge) -> bool {
        match edge {
            Edge::Top => self.top,
            Edge::Right => self.right,
            Edge::Bottom => self.bottom,
            Edge::Left => self.left,
        }
    }
}

/// The gap between a surface and the edges it is anchored to, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margin {
    /// From the top edge.
    pub top: u32,
    /// From the right edge.
    pub right: u32,
    /// From the bottom edge.
    pub bottom: u32,
    /// From the left edge.
    pub left: u32,
}

impl Margin {
    /// The margin on `edge`.
    pub fn on(&self, edge: Edge) -> u32 {
        match edge {
            Edge::Top => self.top,
            Edge::Right => self.right,
            Edge::Bottom => self.bottom,
            Edge::Left => self.left,
        }
    }
}

/// A surface's size in logical pixels. A side of 0 stretches between the anchored edges of that axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    /// Width, or 0 to stretch.
    pub width: u32,
    /// Height, or 0 to stretch.
    pub height: u32,
}

/// `size` with its width cut to what is left of `area` when `gap` logical pixels are kept clear at each side: a card that is
/// wider than the room an output (less what a sidebar covers) leaves it. A `gap` of 0 and a stretched width (0) are left alone;
/// a room of nothing still leaves one pixel, since a width of 0 would stretch the surface.
pub fn narrowed(size: Size, gap: u32, area: Rect) -> Size {
    if gap == 0 || size.width == 0 {
        return size;
    }
    let room = (area.width - 2.0 * f64::from(gap)).max(1.0).floor();
    Size {
        width: size.width.min(room as u32),
        height: size.height,
    }
}

/// The rectangle a surface takes on `output`. All numbers are whole, because the tree takes whole sizes and a fractional
/// position blurs a picture drawn for a pixel grid. A stretched side that has no pair of anchors falls back to the output's
/// full side.
pub fn place(anchor: Anchor, size: Size, margin: Margin, output: Rect) -> Rect {
    let width = if size.width > 0 {
        f64::from(size.width)
    } else if anchor.left && anchor.right {
        (output.width - f64::from(margin.left) - f64::from(margin.right)).max(0.0)
    } else {
        output.width
    };
    let height = if size.height > 0 {
        f64::from(size.height)
    } else if anchor.top && anchor.bottom {
        (output.height - f64::from(margin.top) - f64::from(margin.bottom)).max(0.0)
    } else {
        output.height
    };
    let x = if anchor.left {
        output.x + f64::from(margin.left)
    } else if anchor.right {
        output.right() - width - f64::from(margin.right)
    } else {
        output.x + ((output.width - width) / 2.0).floor()
    };
    let y = if anchor.top {
        output.y + f64::from(margin.top)
    } else if anchor.bottom {
        output.bottom() - height - f64::from(margin.bottom)
    } else {
        output.y + ((output.height - height) / 2.0).floor()
    };
    Rect::new(x.round(), y.round(), width.round(), height.round())
}

/// The room a surface reserves along `edge`: its extent across that edge plus the margin on it. The surface must be anchored
/// to the edge, or the answer is 0.
pub fn exclusive_zone(edge: Edge, anchor: Anchor, rect: Rect, margin: Margin) -> u32 {
    if !anchor.has(edge) {
        return 0;
    }
    let extent = match edge {
        Edge::Top | Edge::Bottom => rect.height,
        Edge::Left | Edge::Right => rect.width,
    };
    // A rectangle's extent is whole by construction; the clamp only guards a negative one from a bad output.
    extent.max(0.0) as u32 + margin.on(edge)
}

/// Which side of the anchor rectangle a popup opens on first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Below it.
    Below,
    /// Above it.
    Above,
    /// To its right.
    Right,
    /// To its left.
    Left,
}

/// How a popup lines up with the rectangle it opens from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Its start edge meets the anchor's start edge.
    Start,
    /// Centred on the anchor.
    Centre,
    /// Its end edge meets the anchor's end edge.
    End,
}

/// The place of a popup of `size` that opens from `anchor` on `side`, `gap` logical pixels away, kept inside `bounds`.
///
/// If the preferred side has no room and the opposite side has, the popup flips to it. Whatever still sticks out is
/// slid back inside, so a popup is never cut by the edge of the output (a popup larger than `bounds` keeps its start edge).
pub fn place_popup(
    anchor: Rect,
    size: (f64, f64),
    side: Side,
    align: Align,
    gap: f64,
    bounds: Rect,
) -> Rect {
    let (width, height) = size;
    let fits = |side: Side| match side {
        Side::Below => anchor.bottom() + gap + height <= bounds.bottom(),
        Side::Above => anchor.y - gap - height >= bounds.y,
        Side::Right => anchor.right() + gap + width <= bounds.right(),
        Side::Left => anchor.x - gap - width >= bounds.x,
    };
    let opposite = match side {
        Side::Below => Side::Above,
        Side::Above => Side::Below,
        Side::Right => Side::Left,
        Side::Left => Side::Right,
    };
    let side = if !fits(side) && fits(opposite) {
        opposite
    } else {
        side
    };
    let across = |start: f64, extent: f64, own: f64| match align {
        Align::Start => start,
        Align::Centre => start + (extent - own) / 2.0,
        Align::End => start + extent - own,
    };
    let (x, y) = match side {
        Side::Below => (across(anchor.x, anchor.width, width), anchor.bottom() + gap),
        Side::Above => (
            across(anchor.x, anchor.width, width),
            anchor.y - gap - height,
        ),
        Side::Right => (
            anchor.right() + gap,
            across(anchor.y, anchor.height, height),
        ),
        Side::Left => (
            anchor.x - gap - width,
            across(anchor.y, anchor.height, height),
        ),
    };
    let slide = |at: f64, own: f64, low: f64, high: f64| (at.min(high - own)).max(low);
    Rect::new(
        slide(x, width, bounds.x, bounds.right()).round(),
        slide(y, height, bounds.y, bounds.bottom()).round(),
        width.round(),
        height.round(),
    )
}

/// The largest side of a picture the tree takes.
pub const MAX_SIDE: u32 = 8192;

/// The most bytes of a picture the tree takes.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// The most pixels of one piece of a picture over a whole output. The plugin thread copies a whole picture for every write, so a
/// cover is cut into pieces that one turn can write in about a budget (`timing::BUDGET`): a million pixels is 4 MiB, about 3 ms.
pub const TILE_PIXELS: f64 = 2_200_000.0;

/// The widest and the tallest piece of a cover, in pixels: 2048 by 1080 is under [`TILE_PIXELS`], and a 1080p output is one piece.
const TILE_WIDE: f64 = 2048.0;
const TILE_HIGH: f64 = 1080.0;

/// The pieces a picture over a whole output of `width` by `height` logical pixels at `scale` is made in, as rectangles in the
/// output's own logical pixels: one when the picture is at most [`TILE_PIXELS`] (and fits the tree's limits), else a grid of tiles
/// that each are, so nothing is made smaller. Tile edges are whole multiples of 4 logical pixels (which are whole device pixels at every scale in steps
/// of a quarter), so neighbouring pictures meet on a pixel edge.
pub fn tiles(width: f64, height: f64, scale: f64) -> Vec<Rect> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let (width, height) = (width.max(1.0), height.max(1.0));
    let (pixels_wide, pixels_high) = ((width * scale).ceil(), (height * scale).ceil());
    let fits = pixels_wide <= f64::from(MAX_SIDE)
        && pixels_high <= f64::from(MAX_SIDE)
        && pixels_wide * pixels_high <= TILE_PIXELS;
    if fits {
        return vec![Rect::new(0.0, 0.0, width, height)];
    }
    // Pieces of at most 2048 by 1080 pixels, with room for the rounding of a fractional scale.
    let columns = (pixels_wide / TILE_WIDE).ceil().max(1.0) as usize;
    let rows = (pixels_high / TILE_HIGH).ceil().max(1.0) as usize;
    let edge = |count: usize, at: usize, extent: f64| {
        if at == count {
            extent
        } else {
            ((at as f64 * extent / count as f64) / 4.0).round() * 4.0
        }
    };
    let mut tiles = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            let (left, right) = (
                edge(columns, column, width),
                edge(columns, column + 1, width),
            );
            let (top, bottom) = (edge(rows, row, height), edge(rows, row + 1, height));
            tiles.push(Rect::new(left, top, right - left, bottom - top));
        }
    }
    tiles
}

/// The picture size in pixels for a node of `width` by `height` logical pixels at `scale`, and the scale it really has. A
/// picture over the tree's limits is made smaller (the compositor stretches it over the node), evenly on both sides, so a
/// bar on a very large output is blurrier, never refused.
pub fn picture_size(width: f64, height: f64, scale: f64) -> (u32, u32, f64) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = width.max(1.0);
    let height = height.max(1.0);
    let by_side = f64::from(MAX_SIDE) / (width * scale).max(height * scale).max(1.0);
    let by_bytes = (MAX_BYTES as f64 / 4.0 / (width * scale * height * scale)).sqrt();
    let fit = by_side.min(by_bytes).min(1.0);
    let mut scale = scale * fit;
    let pixels =
        |logical: f64, scale: f64| ((logical * scale).ceil().max(1.0) as u32).min(MAX_SIDE);
    // Rounding each side up can put a picture a few bytes over the limit; take a hair off the scale until it fits.
    while u64::from(pixels(width, scale)) * u64::from(pixels(height, scale)) * 4 > MAX_BYTES {
        scale *= 0.999;
    }
    (pixels(width, scale), pixels(height, scale), scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    const SECOND: Rect = Rect::new(1920.0, 0.0, 1280.0, 720.0);

    #[test]
    fn a_wide_surface_is_narrowed_to_the_room_that_is_left_and_only_then() {
        let card = Size {
            width: 360,
            height: 100,
        };
        let area = |width| Rect::new(0.0, 0.0, width, 600.0);
        assert_eq!(narrowed(card, 16, area(1920.0)), card);
        assert_eq!(narrowed(card, 16, area(392.0)), card);
        assert_eq!(narrowed(card, 16, area(300.0)).width, 268);
        assert_eq!(narrowed(card, 0, area(300.0)), card, "no gap, no narrowing");
        assert_eq!(
            narrowed(card, 16, area(20.0)).width,
            1,
            "never 0, which stretches"
        );
        let stretched = Size {
            width: 0,
            height: 32,
        };
        assert_eq!(narrowed(stretched, 16, area(300.0)), stretched);
    }

    #[test]
    fn a_top_bar_stretches_across_and_sits_at_the_top() {
        let bar = place(
            Anchor::TOP_BAR,
            Size {
                width: 0,
                height: 32,
            },
            Margin::default(),
            OUTPUT,
        );
        assert_eq!(bar, Rect::new(0.0, 0.0, 1920.0, 32.0));
    }

    #[test]
    fn a_margin_insets_a_stretched_surface_on_both_sides() {
        let margin = Margin {
            top: 6,
            right: 8,
            bottom: 0,
            left: 8,
        };
        let bar = place(
            Anchor::TOP_BAR,
            Size {
                width: 0,
                height: 32,
            },
            margin,
            SECOND,
        );
        assert_eq!(bar, Rect::new(1928.0, 6.0, 1264.0, 32.0));
    }

    #[test]
    fn a_dock_is_centred_on_the_bottom_edge_above_its_margin() {
        let margin = Margin {
            bottom: 10,
            ..Margin::default()
        };
        let dock = place(
            Anchor::BOTTOM,
            Size {
                width: 600,
                height: 64,
            },
            margin,
            OUTPUT,
        );
        assert_eq!(dock, Rect::new(660.0, 1006.0, 600.0, 64.0));
    }

    #[test]
    fn an_unanchored_surface_is_centred_and_rounded_to_whole_pixels() {
        let card = place(
            Anchor::CENTRE,
            Size {
                width: 401,
                height: 301,
            },
            Margin::default(),
            OUTPUT,
        );
        assert_eq!(card, Rect::new(759.0, 389.0, 401.0, 301.0));
    }

    #[test]
    fn a_corner_anchor_takes_the_margin_on_both_its_edges() {
        let margin = Margin {
            top: 40,
            right: 12,
            ..Margin::default()
        };
        let toast = place(
            Anchor::TOP_RIGHT,
            Size {
                width: 320,
                height: 64,
            },
            margin,
            OUTPUT,
        );
        assert_eq!(toast, Rect::new(1588.0, 40.0, 320.0, 64.0));
    }

    #[test]
    fn the_exclusive_zone_is_the_extent_across_the_edge_plus_its_margin() {
        let margin = Margin {
            top: 6,
            ..Margin::default()
        };
        let rect = place(
            Anchor::TOP_BAR,
            Size {
                width: 0,
                height: 32,
            },
            margin,
            OUTPUT,
        );
        assert_eq!(exclusive_zone(Edge::Top, Anchor::TOP_BAR, rect, margin), 38);
        assert_eq!(
            exclusive_zone(Edge::Bottom, Anchor::TOP_BAR, rect, margin),
            0,
            "not anchored there"
        );
    }

    #[test]
    fn a_popup_opens_below_its_anchor_and_flips_above_when_there_is_no_room() {
        let bounds = OUTPUT;
        let from = Rect::new(100.0, 10.0, 80.0, 24.0);
        let below = place_popup(from, (300.0, 200.0), Side::Below, Align::Start, 4.0, bounds);
        assert_eq!(below, Rect::new(100.0, 38.0, 300.0, 200.0));
        let low = Rect::new(100.0, 1040.0, 80.0, 24.0);
        let flipped = place_popup(low, (300.0, 200.0), Side::Below, Align::Start, 4.0, bounds);
        assert_eq!(flipped.y, 836.0, "above the anchor: 1040 - 4 - 200");
    }

    #[test]
    fn a_popup_is_slid_back_inside_the_output_and_never_cut() {
        let from = Rect::new(1900.0, 0.0, 20.0, 32.0);
        let popup = place_popup(
            from,
            (400.0, 300.0),
            Side::Below,
            Align::Centre,
            6.0,
            OUTPUT,
        );
        assert_eq!(popup.right(), 1920.0, "slid left until it fits");
        let huge = place_popup(
            from,
            (3000.0, 300.0),
            Side::Below,
            Align::Start,
            0.0,
            OUTPUT,
        );
        assert_eq!(
            huge.x, 0.0,
            "a popup wider than the output starts at its edge"
        );
    }

    #[test]
    fn a_popup_aligns_to_the_end_or_the_centre_of_its_anchor() {
        let from = Rect::new(1000.0, 0.0, 100.0, 32.0);
        let end = place_popup(from, (300.0, 100.0), Side::Below, Align::End, 0.0, OUTPUT);
        assert_eq!(end.x, 800.0);
        let centre = place_popup(
            from,
            (300.0, 100.0),
            Side::Below,
            Align::Centre,
            0.0,
            OUTPUT,
        );
        assert_eq!(centre.x, 900.0);
    }

    #[test]
    fn a_submenu_opens_to_the_right_and_flips_left_at_the_edge() {
        let row = Rect::new(1700.0, 200.0, 200.0, 28.0);
        let menu = place_popup(row, (200.0, 160.0), Side::Right, Align::Start, 2.0, OUTPUT);
        assert_eq!(
            menu.x, 1498.0,
            "no room on the right, so it opens on the left: 1700 - 2 - 200"
        );
    }

    #[test]
    fn pictures_are_sized_for_the_scale_and_shrunk_inside_the_trees_limits() {
        assert_eq!(picture_size(1280.0, 32.0, 1.0), (1280, 32, 1.0));
        assert_eq!(picture_size(1280.0, 32.0, 2.0), (2560, 64, 2.0));
        let (w, _, scale) = picture_size(1707.0, 32.0, 1.5);
        assert_eq!(w, 2561, "fractional scales round the picture up");
        assert_eq!(scale, 1.5);
        let (w, h, scale) = picture_size(7680.0, 40.0, 2.0);
        assert!(w <= MAX_SIDE && h >= 1, "{w}x{h}");
        assert!(scale < 2.0 && scale > 1.0, "{scale}");
        let (w, h, _) = picture_size(4000.0, 4000.0, 2.0);
        assert!(u64::from(w) * u64::from(h) * 4 <= MAX_BYTES, "{w}x{h}");
    }

    #[test]
    fn a_picture_of_a_1080p_output_or_less_is_one_tile_and_a_larger_one_is_cut_at_full_resolution()
    {
        assert_eq!(
            tiles(1920.0, 1080.0, 1.0),
            vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)],
            "2 million pixels is the most one write copies in a turn"
        );
        for (width, height, scale) in [
            (1920.0, 1080.0, 2.0),
            (2560.0, 1440.0, 1.0),
            (5120.0, 2880.0, 1.0),
            (3840.0, 2160.0, 2.0),
            (7680.0, 4320.0, 1.0),
            (2560.0, 1440.0, 2.0),
            (1920.0, 1080.0, 4.0),
        ] {
            let cut = tiles(width, height, scale);
            assert!(
                cut.len() > 1,
                "{width}x{height} at {scale} is over the limits"
            );
            let covered: f64 = cut.iter().map(|tile| tile.width * tile.height).sum();
            assert!(
                (covered - width * height).abs() < 0.5,
                "the tiles cover the output exactly once: {covered} of {}",
                width * height
            );
            for tile in &cut {
                let (w, h, effective) = picture_size(tile.width, tile.height, scale);
                assert_eq!(effective, scale, "no tile is shrunk: {tile:?}");
                assert!(
                    w <= MAX_SIDE && u64::from(w) * u64::from(h) * 4 <= MAX_BYTES,
                    "{w}x{h}"
                );
                assert!(
                    f64::from(w) * f64::from(h) <= TILE_PIXELS * 1.05,
                    "one write of a tile is a turn's: {w}x{h}"
                );
                assert!(
                    tile.x >= 0.0
                        && tile.right() <= width
                        && tile.y >= 0.0
                        && tile.bottom() <= height
                );
                assert_eq!(tile.x.fract(), 0.0, "whole logical pixels: {tile:?}");
            }
            for (at, first) in cut.iter().enumerate() {
                for second in &cut[at + 1..] {
                    let apart = first.right() <= second.x
                        || second.right() <= first.x
                        || first.bottom() <= second.y
                        || second.bottom() <= first.y;
                    assert!(apart, "{first:?} and {second:?} overlap");
                }
            }
        }
    }
}
