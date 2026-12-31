//! Where the sidebar's parts are: the panel, its sensor and pill, the corners, and what the other surfaces are told.
//!
//! Every function is pure: sizes are logical pixels of the sidebar's output, positions are in that output's own pixels, and
//! the rules are the QML's (`TerminalSidebar.qml`, cited with each). `design/surfaces/sidebar.md` has the tables.

use bingux_shell_host::Rect;
use bingux_ui::style::Desk;

/// `Theme.barHeight`: the bar's height, which the top-edge sidebar sits under and the side sidebars' header repeats.
pub const BAR_HEIGHT: f64 = Desk::BAR_HEIGHT as f64;
/// `Theme.gap`: the sensor's width at rest, and the inset of the panel's content.
pub const GAP: f64 = Desk::GAP as f64;
/// `Theme.shellRadius` (`cardRadius + 4`).
pub const SHELL_RADIUS: f64 = Desk::SHELL_RADIUS as f64;
/// A drag shorter than this changes nothing (`TerminalSidebar.qml:325`).
pub const MOVE_SLOP: f64 = 6.0;
/// A release at or over this extent opens the sidebar; under it closes it (`closeThreshold`, `:214`).
pub const CLOSE_THRESHOLD: f64 = 150.0;
/// The pill follows the pointer along the edge after the pointer moved this far from it (`followThreshold`, `:215`).
pub const FOLLOW_THRESHOLD: f64 = 96.0;
/// The narrowest a side sidebar is (`minimumSideWidth`, `:261`).
pub const MIN_SIDE_WIDTH: f64 = 250.0;
/// The widest side sidebar, as a share of the output's width (`maxSideWidth`, `:260`).
pub const MAX_SIDE_SHARE: f64 = 0.3;
/// The part of the edge the sensor and the pill may be on: from 30% to 70% of its length (`:243-245`).
pub const HANDLE_SPAN: (f64, f64) = (0.3, 0.7);
/// The pill along the edge, and across it.
pub const PILL_LENGTH: f64 = 72.0;
pub const PILL_THICKNESS: f64 = 24.0;
/// The sensor's width while the sidebar is open or a gesture started open, with a fullscreen window up, and at rest.
pub const SENSOR_OPEN: f64 = 24.0;
pub const SENSOR_FULLSCREEN: f64 = 2.0;
pub const SENSOR_REST: f64 = GAP;
/// `Theme.dockExclusiveHeight`: the room the dock takes at the bottom, which the top-edge pill keeps clear of (`:241`). The QML
/// kept it a constant, whatever the dock's icon size was (it read no `dockTopFromBottom`), so the sidebar does not follow the
/// dock's published edge: it keeps clear of the dock's room only while the dock is on (`desktop.dock`).
pub const DOCK_CLEARANCE: f64 = bingux_shell_host::dock_edge::EXCLUSIVE_HEIGHT;
/// The share of the screen's width or height a sidebar takes when nothing was saved (`widthFraction`, `heightFraction`).
pub const DEFAULT_WIDTH_FRACTION: f64 = 0.3;
pub const DEFAULT_HEIGHT_FRACTION: f64 = 0.4;

/// The edge the sidebar is docked to. It is never the bottom (`["left", "top", "right"]`, `:413`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    #[default]
    Right,
}

impl Edge {
    /// The edge a name stands for.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "left" => Some(Self::Left),
            "top" => Some(Self::Top),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    /// The name the settings and `sidebar::status` use.
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Top => "top",
            Self::Right => "right",
        }
    }

    /// Whether the sidebar is a column down a side.
    pub fn is_side(self) -> bool {
        self != Self::Top
    }

    /// Every edge, in the order of the position control.
    pub const ALL: [Edge; 3] = [Edge::Left, Edge::Top, Edge::Right];

    /// The accessible name of the edge's segment in the position control (`Sidebar on the Left`).
    pub fn menu_label(self) -> &'static str {
        match self {
            Self::Left => "Sidebar on the Left",
            Self::Top => "Sidebar on the Top",
            Self::Right => "Sidebar on the Right",
        }
    }

    /// How far the position control turns the sidebar icon, which points left, to show this edge.
    pub fn glyph_degrees(self) -> f32 {
        match self {
            Self::Left => 0.0,
            Self::Top => 90.0,
            Self::Right => 180.0,
        }
    }
}

/// The sizes the sidebar has saved: shares of the output's width (side edges) and height (the top edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fractions {
    pub width: f64,
    pub height: f64,
}

impl Default for Fractions {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH_FRACTION,
            height: DEFAULT_HEIGHT_FRACTION,
        }
    }
}

/// The output the sidebar is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub width: f64,
    pub height: f64,
}

impl Screen {
    /// The widest a side sidebar is: `floor(width * 0.3)`.
    pub fn max_side_width(self) -> f64 {
        (self.width * MAX_SIDE_SHARE).floor()
    }

    /// The narrowest: 250, or the widest if that is less.
    pub fn min_side_width(self) -> f64 {
        MIN_SIDE_WIDTH.min(self.max_side_width())
    }

    /// The most a drag may reach: the widest side sidebar, or the output less the bar for the top edge (`maximumExtent`).
    pub fn maximum_extent(self, edge: Edge) -> f64 {
        if edge == Edge::Top {
            self.height - BAR_HEIGHT
        } else {
            self.max_side_width()
        }
    }

    /// The length of the edge the sidebar is docked to.
    pub fn edge_length(self, edge: Edge) -> f64 {
        if edge == Edge::Top {
            self.width
        } else {
            self.height
        }
    }

    /// The part of the edge the sensor and the pill stay in (`handleStart`, `handleEnd`).
    pub fn handle_range(self, edge: Edge) -> (f64, f64) {
        let length = self.edge_length(edge);
        (
            (length * HANDLE_SPAN.0).ceil(),
            (length * HANDLE_SPAN.1).floor(),
        )
    }

    /// How far down the pill may go on a top-edge sidebar (`usableBottom`).
    pub fn usable_bottom(self, dock: bool) -> f64 {
        self.height - if dock { DOCK_CLEARANCE } else { 0.0 }
    }

    /// The panel's size along the sidebar's axis when it is at rest or being dragged (`panel.extent`, `:660`). `drag` is the
    /// extent the pointer has dragged it to, while it is dragged.
    pub fn extent(self, edge: Edge, saved: Fractions, drag: Option<f64>) -> f64 {
        if edge == Edge::Top {
            match drag {
                Some(drag) => drag.max(1.0),
                None => (self.height * saved.height).round(),
            }
        } else {
            let at_rest = self
                .max_side_width()
                .min((self.width * saved.width).round());
            self.min_side_width().max(drag.unwrap_or(at_rest))
        }
    }
}

/// `round(extent * reveal)`: what the sidebar covers of its edge, and the room it reserves.
pub fn revealed(extent: f64, reveal: f64) -> f64 {
    (extent * reveal).round()
}

/// The corner joins' size: the outside of the desktop's rounded corner, which grows with the sidebar and is none in a fullscreen
/// window (`desktopCornerSize`, `:263`). `shown` is `extent * reveal`.
pub fn corner_size(fullscreen: bool, shown: f64, maximum: f64) -> f64 {
    if fullscreen {
        return 0.0;
    }
    (SHELL_RADIUS * 1.5 * (shown.max(0.0) / maximum.max(1.0)).min(1.0)).round()
}

/// Where the panel is when it is fully out, in the output's own pixels (`panel`, `panelSurface`, `:660-704`).
pub fn panel_rect(edge: Edge, screen: Screen, extent: f64) -> Rect {
    match edge {
        Edge::Right => Rect::new(screen.width - extent, 0.0, extent, screen.height),
        Edge::Left => Rect::new(0.0, 0.0, extent, screen.height),
        Edge::Top => Rect::new(0.0, BAR_HEIGHT, screen.width, extent),
    }
}

/// How far the panel is from `panel_rect` at `reveal` (the `Translate` of `panelSurface`, `:701-704`).
pub fn slide(edge: Edge, extent: f64, reveal: f64) -> (f64, f64) {
    let behind = (1.0 - reveal) * extent;
    match edge {
        Edge::Right => (behind, 0.0),
        Edge::Left => (-behind, 0.0),
        Edge::Top => (0.0, -behind),
    }
}

/// What the other surfaces keep clear of, in logical pixels of the sidebar's output (`leftInset`, `rightInset`, `topInset`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub left: u32,
    pub right: u32,
    pub top: u32,
}

impl Insets {
    /// The insets while `visible` and `shown` pixels of the panel are out on `edge`.
    pub fn of(edge: Edge, visible: bool, shown: f64) -> Self {
        let shown = if visible {
            shown.round().max(0.0) as u32
        } else {
            0
        };
        match edge {
            Edge::Left => Self {
                left: shown,
                ..Self::default()
            },
            Edge::Right => Self {
                right: shown,
                ..Self::default()
            },
            Edge::Top => Self {
                top: shown,
                ..Self::default()
            },
        }
    }
}

/// The sensor's width (and height) for the state of the sidebar (`grabWidth`, `:1137`).
pub fn sensor_width(opened_or_started_open: bool, fullscreen: bool) -> f64 {
    if opened_or_started_open {
        SENSOR_OPEN
    } else if fullscreen {
        SENSOR_FULLSCREEN
    } else {
        SENSOR_REST
    }
}

/// Where along the edge the pill's top (side edges) or left (top edge) goes: centred on `position`, kept in the handle's range
/// (`baseTop`, `baseLeft`, `:1222-1223`).
pub fn pill_start(position: f64, range: (f64, f64)) -> f64 {
    let start = position - PILL_LENGTH / 2.0;
    range.0.max(start.min(range.1 - PILL_LENGTH))
}

/// The pill window's size: along the edge `PILL_LENGTH`, across it `PILL_THICKNESS`.
pub fn pill_size(edge: Edge) -> (f64, f64) {
    if edge == Edge::Top {
        (PILL_LENGTH, PILL_THICKNESS)
    } else {
        (PILL_THICKNESS, PILL_LENGTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Screen = Screen {
        width: 1920.0,
        height: 1080.0,
    };

    #[test]
    fn the_defaults_at_1080p_are_the_qml_s() {
        let saved = Fractions::default();
        assert_eq!(HD.max_side_width(), 576.0);
        assert_eq!(HD.min_side_width(), 250.0);
        assert_eq!(HD.extent(Edge::Right, saved, None), 576.0);
        assert_eq!(HD.extent(Edge::Top, saved, None), 432.0);
        assert_eq!(HD.maximum_extent(Edge::Top), 1048.0);
        assert_eq!(HD.handle_range(Edge::Right), (324.0, 756.0));
        assert_eq!(HD.handle_range(Edge::Top), (576.0, 1344.0));
        assert_eq!(HD.usable_bottom(true), 976.0);
    }

    #[test]
    fn the_panel_is_where_the_spec_says_on_each_edge() {
        assert_eq!(
            panel_rect(Edge::Right, HD, 576.0),
            Rect::new(1344.0, 0.0, 576.0, 1080.0)
        );
        assert_eq!(
            panel_rect(Edge::Left, HD, 576.0),
            Rect::new(0.0, 0.0, 576.0, 1080.0)
        );
        assert_eq!(
            panel_rect(Edge::Top, HD, 432.0),
            Rect::new(0.0, 32.0, 1920.0, 432.0)
        );
    }

    #[test]
    fn a_drag_keeps_the_minimum_and_a_saved_width_the_maximum() {
        let saved = Fractions::default();
        assert_eq!(HD.extent(Edge::Right, saved, Some(100.0)), 250.0);
        assert_eq!(HD.extent(Edge::Right, saved, Some(400.0)), 400.0);
        let wide = Fractions {
            width: 0.9,
            ..saved
        };
        assert_eq!(HD.extent(Edge::Right, wide, None), 576.0);
        assert_eq!(HD.extent(Edge::Top, saved, Some(0.0)), 1.0);
        let narrow = Screen {
            width: 1280.0,
            height: 800.0,
        };
        assert_eq!(narrow.max_side_width(), 384.0);
        let tiny = Screen {
            width: 600.0,
            height: 800.0,
        };
        assert_eq!(tiny.min_side_width(), 180.0, "never more than the widest");
    }

    #[test]
    fn the_panel_slides_by_what_is_not_revealed() {
        assert_eq!(slide(Edge::Right, 576.0, 1.0), (0.0, 0.0));
        assert_eq!(slide(Edge::Right, 576.0, 0.0), (576.0, 0.0));
        assert_eq!(slide(Edge::Left, 576.0, 0.5), (-288.0, 0.0));
        assert_eq!(slide(Edge::Top, 432.0, 0.25), (0.0, -324.0));
    }

    #[test]
    fn the_corner_grows_with_the_panel_and_goes_in_fullscreen() {
        assert_eq!(corner_size(false, 576.0, 576.0), 36.0);
        assert_eq!(corner_size(false, 288.0, 576.0), 18.0);
        assert_eq!(corner_size(false, 0.0, 576.0), 0.0);
        assert_eq!(corner_size(true, 576.0, 576.0), 0.0);
        assert_eq!(
            corner_size(false, 900.0, 576.0),
            36.0,
            "capped at the full size"
        );
    }

    #[test]
    fn insets_follow_the_panel_on_its_own_edge_only_while_it_is_visible() {
        assert_eq!(
            Insets::of(Edge::Right, true, 575.6),
            Insets {
                right: 576,
                ..Insets::default()
            }
        );
        assert_eq!(Insets::of(Edge::Left, false, 576.0), Insets::default());
        assert_eq!(
            Insets::of(Edge::Top, true, 10.0),
            Insets {
                top: 10,
                ..Insets::default()
            }
        );
    }

    #[test]
    fn the_sensor_is_wide_when_open_and_thin_under_a_fullscreen_window() {
        assert_eq!(sensor_width(true, true), 24.0);
        assert_eq!(sensor_width(false, true), 2.0);
        assert_eq!(sensor_width(false, false), 8.0);
    }

    #[test]
    fn the_pill_stays_in_the_middle_of_the_edge() {
        let range = HD.handle_range(Edge::Right);
        assert_eq!(pill_start(540.0, range), 504.0);
        assert_eq!(pill_start(0.0, range), 324.0);
        assert_eq!(pill_start(1000.0, range), 684.0);
        assert_eq!(pill_size(Edge::Right), (24.0, 72.0));
        assert_eq!(pill_size(Edge::Top), (72.0, 24.0));
    }
}
