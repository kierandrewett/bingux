//! Where things go: which controls of the right zone fit, and where a popup of the bar opens.
//!
//! Pure functions of numbers, so the rules of `shell.qml` (the overflow budget, `overflowItems`) and of `ShellPopup.qml`
//! (placement, clamping, the safe areas) are tested without a compositor or a font.

use std::collections::BTreeMap;

use bingux_shell_host::Rect;

/// The bar's height, `Theme.barHeight`.
pub const BAR_HEIGHT: f64 = 32.0;
/// The gap between controls, `Theme.barControlGap`.
pub const CONTROL_GAP: f64 = 2.0;
/// `Theme.gap`: the gap between the bar's edge zones and the clock's, and between a popup and its anchor and the output.
pub const GAP: f64 = 8.0;
/// A control that is only an icon: `Theme.barEdgeHitWidth` (the search button, More and the bell without a badge).
pub const EDGE_WIDTH: f64 = 48.0;

/// The right zone's controls, in the order the bar draws them by default.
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

impl Control {
    /// The name `desktop.layout` and `top-bar.ini` give the control (`shell.qml` `controlNames`).
    pub const fn name(self) -> &'static str {
        match self {
            Control::Capture => "capture",
            Control::Tray => "tray",
            Control::Privacy => "privacy",
            Control::Metrics => "metrics",
            Control::Keyboard => "keyboard",
            Control::Overflow => "overflow",
            Control::Controls => "controls",
            Control::Notifications => "notifications",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        RIGHT_ORDER
            .iter()
            .copied()
            .find(|control| control.name() == name.trim())
    }
}

/// The zones of `desktop.layout` in the order `orderedControls` reads them (`shell.qml:866-868`).
const ZONES: [&str; 4] = ["top-left", "top-center", "top-right", "dock"];

/// The controls of the right zone and their order (`StatusBar.qml:58-61`; `orderedControls`, `zoneFor` and `chosen` of
/// `shell.qml:803-875`).
///
/// With a saved `desktop.layout` the names of its zones are read in the order top-left, top-center, top-right, dock; a control
/// is in the right zone when the layout puts it in `top-right`, so one it names nowhere or in another zone is not drawn there.
/// The More button is in the right zone unless the layout puts it elsewhere, after the controls the layout names when it is not
/// named. With no layout the order is the `order` of `top-bar.ini` (`saved_order`, names joined by commas) and every control
/// follows, the ones it does not name in the default order after.
pub fn right_order(
    layout: Option<&BTreeMap<String, Vec<String>>>,
    saved_order: &str,
) -> Vec<Control> {
    let names: Vec<&str> = match layout {
        Some(layout) => ZONES
            .iter()
            .filter_map(|zone| layout.get(*zone))
            .flatten()
            .map(String::as_str)
            .collect(),
        None => saved_order.split(',').collect(),
    };
    let mut ordered: Vec<Control> = Vec::new();
    for name in names {
        if let Some(control) = Control::from_name(name)
            && !ordered.contains(&control)
        {
            ordered.push(control);
        }
    }
    for control in RIGHT_ORDER {
        if !ordered.contains(&control) {
            ordered.push(control);
        }
    }
    let Some(layout) = layout else {
        return ordered;
    };
    let zone_of = |control: Control| {
        layout
            .iter()
            .find(|(_, members)| members.iter().any(|member| member == control.name()))
            .map(|(zone, _)| zone.as_str())
    };
    ordered
        .into_iter()
        .filter(|control| match (control, zone_of(*control)) {
            (Control::Overflow, None) => true,
            (_, zone) => zone == Some("top-right"),
        })
        .collect()
}

/// One thing in a zone of the bar. The controls are the eight of the right zone; the search button and the clock move between
/// zones with a layout; the spacers and decorations exist only in a saved layout (`DesktopLayout.js:19-50`).
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Search,
    Clock,
    Control(Control),
    /// `spacer:N`: a gap of this many px (`widgetOptions[id].width`, 20 by default, `BarSpace.qml:7`).
    Spacer(f64),
    /// `spring:N`: a gap that takes the room the zone has left, 8 px at least (`BarSpace.qml:11`).
    Spring,
    /// `label:N`: this text (`widgetOptions[id].label`, "Label" by default).
    Label(String),
    /// `icon:N`: this symbolic icon (`widgetOptions[id].icon`, "starred-symbolic" by default).
    Icon(String),
}

impl Item {
    /// A spacing item or a decoration: it follows the zone it stands in and never moves into More.
    pub fn is_filler(&self) -> bool {
        !matches!(self, Item::Control(_) | Item::Search | Item::Clock)
    }
}

/// Which items stand in which zone of the bar. `native` is the layout the bar has with nothing saved (the search button at the left,
/// the clock in the middle, the controls at the right): it is laid out as the QML's `nativeTopBarLayout` is, the clock in the exact
/// middle and the right zone in what the clock leaves. Any other layout puts each zone in a row of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub native: bool,
    pub left: Vec<Item>,
    pub center: Vec<Item>,
    pub right: Vec<Item>,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self::native(&RIGHT_ORDER)
    }
}

impl Arrangement {
    /// The native layout with the right zone's controls in `order`.
    pub fn native(order: &[Control]) -> Self {
        Self {
            native: true,
            left: vec![Item::Search],
            center: vec![Item::Clock],
            right: order.iter().copied().map(Item::Control).collect(),
        }
    }

    /// The right zone's controls, in order.
    pub fn right_controls(&self) -> Vec<Control> {
        self.right
            .iter()
            .filter_map(|item| match item {
                Item::Control(control) => Some(*control),
                _ => None,
            })
            .collect()
    }

    fn zones(&self) -> [&Vec<Item>; 3] {
        [&self.center, &self.left, &self.right]
    }
}

/// The text a person set for a widget (`desktop.widget_options`): what a spacer, a label and an icon read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub label: Option<String>,
    pub icon: Option<String>,
    pub width: Option<i64>,
}

/// Whether `name` is `kind` or `kind:N` with N a number of one to four digits not starting with 0 (`DesktopLayout.isSpacing` and
/// `isDecoration`).
fn instance_of(name: &str, kind: &str) -> bool {
    let rest = match name.strip_prefix(kind) {
        Some("") => return true,
        Some(rest) => rest,
        None => return false,
    };
    rest.strip_prefix(':').is_some_and(|digits| {
        (1..=4).contains(&digits.len())
            && !digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn item_named(name: &str, options: &BTreeMap<String, Options>) -> Option<Item> {
    let option = options.get(name).cloned().unwrap_or_default();
    Some(match name {
        "search" => Item::Search,
        "clock" => Item::Clock,
        _ if instance_of(name, "spacer") => Item::Spacer(
            option
                .width
                .filter(|width| *width > 0)
                .map_or(20.0, |width| width as f64),
        ),
        _ if instance_of(name, "spring") => Item::Spring,
        _ if instance_of(name, "label") => {
            Item::Label(option.label.unwrap_or_else(|| "Label".to_owned()))
        }
        _ if instance_of(name, "icon") => {
            Item::Icon(option.icon.unwrap_or_else(|| "starred-symbolic".to_owned()))
        }
        _ => Item::Control(Control::from_name(name)?),
    })
}

/// The bar's zones from the saved layout (`desktop.layout`), the widget options and the saved order of `top-bar.ini`
/// (`shell.qml:795-875`).
///
/// A layout whose left zone is the search button, whose middle is the clock and whose dock is empty, with no spacer, decoration
/// or other item (a Control Centre widget, an extension) in the three zones, is the native one: only its right zone's order counts
/// ([`right_order`]). Otherwise each zone is the names the layout puts in it, in order; a name that is not an item of the bar
/// (`workspaces`, `control-*`, a panel of the sidebar, an extension) and every name of the `dock`, `sidebar` and `control-centre`
/// zones is not drawn here, for those zones are other surfaces' (see `design/surfaces/top-bar.md`). The More button is in the
/// right zone unless the layout puts it elsewhere.
pub fn arrange(
    layout: Option<&BTreeMap<String, Vec<String>>>,
    options: &BTreeMap<String, Options>,
    saved_order: &str,
) -> Arrangement {
    let Some(layout) = layout else {
        return Arrangement::native(&right_order(None, saved_order));
    };
    let zone = |name: &str| layout.get(name).map_or(&[][..], Vec::as_slice);
    let listed = |name: &str| -> bool {
        ["top-left", "top-center", "top-right"]
            .iter()
            .any(|z| zone(z).iter().any(|item| item == name))
    };
    let foreign = ["top-left", "top-center", "top-right"].iter().any(|z| {
        zone(z).iter().any(|id| {
            id.starts_with("control-")
                || id.starts_with("controls-")
                || id.starts_with("extension:")
                || instance_of(id, "spacer")
                || instance_of(id, "spring")
                || instance_of(id, "label")
                || instance_of(id, "icon")
        })
    });
    let native = zone("top-left") == ["search"]
        && zone("top-center") == ["clock"]
        && zone("dock").is_empty()
        && !foreign;
    if native {
        return Arrangement::native(&right_order(Some(layout), saved_order));
    }
    let items = |name: &str| -> Vec<Item> {
        let mut seen: Vec<Item> = Vec::new();
        for id in zone(name) {
            if let Some(item) = item_named(id, options)
                && (item.is_filler() || !seen.contains(&item))
            {
                seen.push(item);
            }
        }
        seen
    };
    let mut right = items("top-right");
    if !listed("overflow") {
        right.push(Item::Control(Control::Overflow));
    }
    Arrangement {
        native: false,
        left: items("top-left"),
        center: items("top-center"),
        right,
    }
}

/// The width of an item that is not a control, from `measure`, which gives the px a text takes.
pub fn filler_width(item: &Item, text_width: impl Fn(&str) -> f64) -> f64 {
    match item {
        Item::Spacer(width) => *width,
        Item::Spring => SPRING_MIN,
        // The face (the text, 220 px at most, or the 16 px icon) and `Theme.barControlPadding` (6) at each side
        // (`DesktopDecoration.qml:12`).
        Item::Label(text) => text_width(text).min(220.0) + 12.0,
        Item::Icon(_) => 16.0 + 12.0,
        Item::Search => EDGE_WIDTH,
        Item::Clock | Item::Control(_) => 0.0,
    }
}

/// The least a flexible gap is (`BarSpace.qml:11`).
pub const SPRING_MIN: f64 = 8.0;

/// What overflows of a custom layout (`overflowItems`, `shell.qml:952-985`): for the zone that has too little room, the tray, then the
/// metrics, then the zone's controls from the last, go into More until the rest fits. `width_of` is an item's width, `None` for a
/// control that is not drawn now. Only controls move: the search button, the clock, spacers and decorations stay.
pub fn overflow_custom(
    arrangement: &Arrangement,
    bar_width: f64,
    width_of: &dyn Fn(&Item) -> Option<f64>,
) -> Vec<Control> {
    let present = |items: &[Item]| -> Vec<Item> {
        items
            .iter()
            .filter(|item| width_of(item).is_some())
            .cloned()
            .collect()
    };
    let (center, left, right) = (
        present(&arrangement.center),
        present(&arrangement.left),
        present(&arrangement.right),
    );
    let demand = |items: &[Item]| -> f64 {
        items
            .iter()
            .map(|item| width_of(item).unwrap_or(0.0))
            .sum::<f64>()
            + items.len().saturating_sub(1) as f64 * CONTROL_GAP
    };
    let spring = |items: &[Item]| items.contains(&Item::Spring);
    let centre_budget = if !left.is_empty() || !right.is_empty() {
        bar_width * 0.4
    } else {
        bar_width - 2.0 * GAP
    };
    let side_budget = if center.is_empty() {
        bar_width / 2.0 - GAP
    } else {
        let taken = if spring(&center) {
            centre_budget
        } else {
            centre_budget.min(demand(&center))
        };
        (bar_width - taken) / 2.0 - GAP
    };
    let groups: [(&Vec<Item>, f64); 3] = [
        (&center, centre_budget),
        (
            &left,
            if center.is_empty() && right.is_empty() {
                bar_width - EDGE_WIDTH - 2.0 * GAP
            } else {
                side_budget
            },
        ),
        (
            &right,
            (if center.is_empty() && left.is_empty() {
                bar_width - GAP
            } else {
                side_budget
            }) - EDGE_WIDTH
                - CONTROL_GAP,
        ),
    ];
    let mut hidden: Vec<Control> = Vec::new();
    for (items, budget) in groups {
        let mut shown = items.clone();
        let order = [
            Item::Control(Control::Tray),
            Item::Control(Control::Metrics),
        ]
        .into_iter()
        .chain(items.iter().rev().cloned());
        for item in order {
            if demand(&shown) <= budget {
                break;
            }
            let Item::Control(control) = item else {
                continue;
            };
            let Some(index) = shown.iter().position(|held| *held == item) else {
                continue;
            };
            shown.remove(index);
            hidden.push(control);
        }
    }
    // In the order the zones list them.
    let mut ordered: Vec<Control> = Vec::new();
    for zone in arrangement.zones() {
        ordered.extend(zone.iter().filter_map(|item| match item {
            Item::Control(control) if hidden.contains(control) => Some(*control),
            _ => None,
        }));
    }
    ordered
}

/// The width of the zone `which` of a custom layout when it holds a spring (`zoneBudget`, `shell.qml:787`), else its content's.
pub fn zone_budget(
    centre_content: f64,
    has_center_spring: bool,
    bar_width: f64,
    center: bool,
) -> f64 {
    let centre = if has_center_spring {
        bar_width * 0.4
    } else {
        (bar_width * 0.4).min(centre_content)
    };
    if center {
        centre
    } else {
        ((bar_width - centre) / 2.0 - GAP).max(0.0)
    }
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
    /// The width of `control`, `None` when it is not drawn now.
    pub fn of(&self, control: Control) -> Option<f64> {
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
pub fn plan(widths: &Widths, budget: f64, order: &[Control]) -> Plan {
    let present: Vec<Control> = order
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
            let Some(width) = widths.of(control).filter(|_| order.contains(&control)) else {
                continue;
            };
            hidden.push(control);
            needed -= width + CONTROL_GAP;
        }
    }
    let shown = order
        .iter()
        .copied()
        .filter(|control| match control {
            Control::Overflow => !hidden.is_empty(),
            other => widths.of(*other).is_some() && !hidden.contains(other),
        })
        .collect();
    let overflow = order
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
        let plan = plan(&widths(), controls_budget(1920.0, 149.0), &RIGHT_ORDER);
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
        let narrow = plan(&widths(), 454.0, &RIGHT_ORDER);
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
        let narrower = plan(&widths(), 406.0, &RIGHT_ORDER);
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
        let plan = plan(&widths(), 0.0, &RIGHT_ORDER);
        assert_eq!(plan.overflow, [Control::Tray, Control::Metrics]);
        assert!(plan.shown.contains(&Control::Keyboard));
        assert!(plan.shown.contains(&Control::Controls));
        assert!(plan.shown.contains(&Control::Notifications));
    }

    #[test]
    fn a_control_that_is_absent_is_not_hidden() {
        let mut absent = widths();
        absent.tray = None;
        let plan = plan(&absent, 300.0, &RIGHT_ORDER);
        assert_eq!(plan.overflow, [Control::Metrics]);
    }

    fn layout(zones: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        zones
            .iter()
            .map(|(zone, names)| {
                (
                    (*zone).to_owned(),
                    names.iter().map(|name| (*name).to_owned()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn with_no_layout_and_no_saved_order_the_order_is_the_default() {
        assert_eq!(right_order(None, ""), RIGHT_ORDER);
    }

    #[test]
    fn the_saved_order_comes_first_and_the_rest_follow_in_the_default_order() {
        assert_eq!(
            right_order(None, "notifications, bogus,tray,notifications"),
            [
                Control::Notifications,
                Control::Tray,
                Control::Capture,
                Control::Privacy,
                Control::Metrics,
                Control::Keyboard,
                Control::Overflow,
                Control::Controls,
            ]
        );
    }

    #[test]
    fn a_layouts_top_right_gives_the_order_and_what_it_leaves_out_is_not_drawn() {
        let saved = layout(&[
            ("top-left", &["search"]),
            ("top-center", &["clock"]),
            ("top-right", &["notifications", "controls", "tray"]),
            ("dock", &[]),
        ]);
        assert_eq!(
            right_order(Some(&saved), ""),
            [
                Control::Notifications,
                Control::Controls,
                Control::Tray,
                // Named nowhere, More stays in the right zone and comes after what the layout names.
                Control::Overflow,
            ]
        );
    }

    #[test]
    fn a_control_the_layout_puts_in_another_zone_is_not_in_the_right_zone() {
        let saved = layout(&[
            ("top-left", &["search", "metrics", "overflow"]),
            ("top-center", &["clock"]),
            ("top-right", &["controls", "notifications"]),
        ]);
        assert_eq!(
            right_order(Some(&saved), ""),
            [Control::Controls, Control::Notifications]
        );
    }

    #[test]
    fn a_saved_order_in_the_ini_is_ignored_once_a_layout_is_saved() {
        let saved = layout(&[("top-right", &["controls", "notifications"])]);
        assert_eq!(
            right_order(Some(&saved), "notifications,controls"),
            [Control::Controls, Control::Notifications, Control::Overflow]
        );
    }

    #[test]
    fn a_control_left_out_of_the_order_neither_overflows_nor_counts() {
        let order = [Control::Controls, Control::Notifications, Control::Overflow];
        let plan = plan(&widths(), 0.0, &order);
        assert!(plan.overflow.is_empty());
        assert_eq!(plan.shown, [Control::Controls, Control::Notifications]);
    }

    #[test]
    fn the_right_zone_is_drawn_in_the_order_given() {
        let order = [Control::Notifications, Control::Controls, Control::Keyboard];
        let plan = plan(&widths(), 1000.0, &order);
        assert_eq!(
            plan.shown,
            [Control::Notifications, Control::Controls, Control::Keyboard]
        );
    }

    fn names(zones: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        layout(zones)
    }

    fn arranged(zones: &[(&str, &[&str])]) -> Arrangement {
        arrange(Some(&names(zones)), &BTreeMap::new(), "")
    }

    const NATIVE_ZONES: [(&str, &[&str]); 4] = [
        ("top-left", &["search"]),
        ("top-center", &["clock"]),
        ("top-right", &["controls", "notifications"]),
        ("dock", &[]),
    ];

    #[test]
    fn the_default_layout_is_the_native_one() {
        assert_eq!(arrange(None, &BTreeMap::new(), ""), Arrangement::default());
        let saved = arranged(&NATIVE_ZONES);
        assert!(saved.native);
        assert_eq!(
            saved.right_controls(),
            [Control::Controls, Control::Notifications, Control::Overflow]
        );
    }

    #[test]
    fn a_spacer_a_decoration_or_a_moved_item_makes_the_layout_custom() {
        let spacer = arranged(&[
            ("top-left", &["search", "spacer:1"]),
            ("top-center", &["clock"]),
            ("top-right", &["controls"]),
        ]);
        assert!(!spacer.native);
        assert_eq!(spacer.left, [Item::Search, Item::Spacer(20.0)]);
        let moved = arranged(&[
            ("top-left", &["search", "tray"]),
            ("top-center", &["clock"]),
            ("top-right", &["controls"]),
        ]);
        assert!(!moved.native, "the tray stands at the left");
        assert_eq!(moved.left, [Item::Search, Item::Control(Control::Tray)]);
        assert_eq!(
            moved.right,
            [
                Item::Control(Control::Controls),
                Item::Control(Control::Overflow)
            ],
            "the tray is not in the right zone and More is"
        );
        let docked = arranged(&[
            ("top-left", &["search"]),
            ("top-center", &["clock"]),
            ("top-right", &["controls"]),
            ("dock", &["metrics"]),
        ]);
        assert!(!docked.native);
    }

    #[test]
    fn the_spacers_decorations_and_their_options_are_read() {
        let mut options = BTreeMap::new();
        options.insert(
            "spacer:2".to_owned(),
            Options {
                width: Some(44),
                ..Options::default()
            },
        );
        options.insert(
            "label:1".to_owned(),
            Options {
                label: Some("Work".to_owned()),
                ..Options::default()
            },
        );
        let saved = arrange(
            Some(&names(&[
                ("top-left", &["search", "label:1", "icon:1", "label:2"]),
                ("top-center", &["spring:1", "clock", "spring:2"]),
                (
                    "top-right",
                    &["spacer:2", "spacer:3", "spacer:0", "spacer:12345"],
                ),
            ])),
            &options,
            "",
        );
        assert_eq!(
            saved.left,
            [
                Item::Search,
                Item::Label("Work".to_owned()),
                Item::Icon("starred-symbolic".to_owned()),
                Item::Label("Label".to_owned())
            ]
        );
        assert_eq!(saved.center, [Item::Spring, Item::Clock, Item::Spring]);
        assert_eq!(
            saved.right[..2],
            [Item::Spacer(44.0), Item::Spacer(20.0)],
            "a width from the options, else 20; ids that are not spacers are dropped"
        );
    }

    #[test]
    fn what_is_not_the_bars_is_not_drawn_in_it() {
        let saved = arranged(&[
            (
                "top-left",
                &["search", "workspaces", "control-lock", "terminal"],
            ),
            ("top-center", &["clock"]),
            ("top-right", &["extension:a/b", "controls"]),
            ("sidebar", &["metrics"]),
        ]);
        assert_eq!(saved.left, [Item::Search]);
        assert_eq!(
            saved.right,
            [
                Item::Control(Control::Controls),
                Item::Control(Control::Overflow)
            ]
        );
    }

    #[test]
    fn a_custom_layout_that_fits_hides_nothing_and_a_narrow_one_moves_the_tray_then_the_metrics() {
        let saved = arranged(&[
            ("top-left", &["search", "spacer:1"]),
            ("top-center", &["clock"]),
            (
                "top-right",
                &["tray", "metrics", "controls", "notifications"],
            ),
        ]);
        let width_of = |item: &Item| -> Option<f64> {
            Some(match item {
                Item::Search => 48.0,
                Item::Clock => 150.0,
                Item::Spacer(width) => *width,
                Item::Control(Control::Tray) => 96.0,
                Item::Control(Control::Metrics) => 140.0,
                Item::Control(Control::Controls) => 112.0,
                Item::Control(Control::Notifications) => 48.0,
                _ => return None,
            })
        };
        assert!(overflow_custom(&saved, 1920.0, &width_of).is_empty());
        // The right zone needs 96 + 140 + 112 + 48 and three gaps: 402. At 700 px its room is
        // (700 - 150) / 2 - 8 - 48 - 2 = 217: the tray goes (306 left), then the metrics (166).
        assert_eq!(
            overflow_custom(&saved, 700.0, &width_of),
            [Control::Tray, Control::Metrics]
        );
    }

    #[test]
    fn a_zone_with_a_spring_is_as_wide_as_the_budget_and_a_zone_without_takes_its_content() {
        assert_eq!(zone_budget(100.0, false, 1000.0, true), 100.0);
        assert_eq!(zone_budget(900.0, false, 1000.0, true), 400.0);
        assert_eq!(zone_budget(100.0, true, 1000.0, true), 400.0);
        assert_eq!(zone_budget(100.0, false, 1000.0, false), 442.0);
        assert_eq!(filler_width(&Item::Spring, |_| 0.0), 8.0);
        assert_eq!(filler_width(&Item::Label("x".into()), |_| 300.0), 232.0);
        assert_eq!(filler_width(&Item::Icon("a".into()), |_| 0.0), 28.0);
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
