//! Which tiles show and where they sit (`ControlCentreOverview.qml:155-212`).
//!
//! The tiles flow in two columns in the order of `desktop.controlOrder`. A tile is visible when the order names it and its
//! own condition holds; the VPN, power and keep-awake tiles span both columns, and Do Not Disturb and Night Light span one
//! column when both show and both otherwise.

use bingux_config::schema::ControlLayout;

use crate::model::Data;

/// The order of the tiles when `desktop.controlOrder` is not set (`DesktopLayout.controlOrder`).
pub const DEFAULT_ORDER: [&str; 7] = [
    "network",
    "bluetooth",
    "vpn",
    "dnd",
    "nightLight",
    "power",
    "awake",
];

/// The sections of the overview, top to bottom, when no `desktop.control_layout` is saved (`ControlLayout.defaults()`,
/// `ControlLayout.js:63-71`).
pub const SECTIONS: [&str; 6] = [
    "controls-header",
    "controls-audio",
    "control-divider",
    "controls-tiles",
    "control-media",
    "control-customise",
];

/// The header's members, left to right, by default.
pub const HEADER: [&str; 6] = [
    "control-account",
    "control-header-space",
    "control-battery",
    "control-settings",
    "control-session",
    "control-lock",
];

/// The two volume rows, top to bottom, by default.
pub const AUDIO: [&str; 2] = ["control-volume", "control-microphone"];

/// The saved grouping of the overview, `desktop.controlLayout` (`ControlCentreOverview.qml:33-38,75`): which sections show and in
/// which order (`control-centre`), and which members of the header and of the volume rows show and in which order. A name a list
/// does not hold is not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Groups {
    pub sections: Vec<String>,
    pub header: Vec<String>,
    pub audio: Vec<String>,
}

impl Default for Groups {
    fn default() -> Self {
        let own = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        Self {
            sections: own(&SECTIONS),
            header: own(&HEADER),
            audio: own(&AUDIO),
        }
    }
}

impl Groups {
    /// The grouping `bingux.toml` holds: `ControlLayout.defaults()` when none is saved or it is not version 1 (the QML's `valid`
    /// refuses anything else), else each group as saved, and an absent group empty (`items`, `ControlLayout.js:76`).
    pub fn from_config(saved: Option<&ControlLayout>) -> Self {
        let Some(saved) = saved.filter(|saved| saved.version == 1) else {
            return Self::default();
        };
        let group = |name: &str| saved.groups.get(name).cloned().unwrap_or_default();
        Self {
            sections: group("control-centre"),
            header: group("controls-header"),
            audio: group("controls-audio"),
        }
    }

    /// Whether the section `id` shows (`sectionRow(id) >= 0`).
    pub fn has_section(&self, id: &str) -> bool {
        self.sections.iter().any(|section| section == id)
    }
}

/// One tile's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub name: &'static str,
    pub row: usize,
    pub column: usize,
    pub span: usize,
}

fn order(data: &Data) -> Vec<String> {
    let mut order: Vec<String> = if data.order.is_empty() {
        DEFAULT_ORDER
            .iter()
            .map(|name| (*name).to_owned())
            .collect()
    } else {
        data.order.clone()
    };
    if !order.iter().any(|name| name == "awake") {
        order.push("awake".to_owned());
    }
    order
}

/// Whether the tile `name` shows (`controlVisible`).
pub fn visible(data: &Data, name: &str) -> bool {
    // A restricted card shows only the tiles the session grants: the network, Do Not Disturb and power mode
    // (`SessionServices.qml:22-27`, `ControlCentreOverview.qml:156-167`).
    if data.restricted && !matches!(name, "network" | "dnd" | "power") {
        return false;
    }
    if name == "awake" && data.awake {
        return true;
    }
    if !data.order.is_empty() && !data.order.iter().any(|item| item == name) {
        return false;
    }
    match name {
        "network" | "bluetooth" => true,
        "vpn" => data.shown.vpn && !data.vpns.is_empty(),
        "dnd" => data.shown.dnd,
        "nightLight" => data.shown.night_light,
        "power" => data.shown.power,
        "awake" => data.shown.awake,
        _ => false,
    }
}

/// How many columns the tile `name` spans (`controlSpan`).
pub fn span(data: &Data, name: &str) -> usize {
    match name {
        "vpn" | "power" | "awake" => 2,
        "dnd" | "nightLight" => {
            if visible(data, "dnd") && visible(data, "nightLight") {
                1
            } else {
                2
            }
        }
        _ => 1,
    }
}

/// The cells of the visible tiles in flow order (`controlCell`).
pub fn cells(data: &Data) -> Vec<Cell> {
    let (mut row, mut column) = (0, 0);
    let mut found = Vec::new();
    for item in order(data) {
        let Some(name) = DEFAULT_ORDER.iter().find(|name| **name == item) else {
            continue;
        };
        if !visible(data, name) {
            continue;
        }
        let span = span(data, name);
        if column + span > 2 {
            row += 1;
            column = 0;
        }
        found.push(Cell {
            name,
            row,
            column,
            span,
        });
        column += span;
        if column == 2 {
            row += 1;
            column = 0;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Vpn;

    fn names(data: &Data) -> Vec<(&'static str, usize, usize, usize)> {
        cells(data)
            .into_iter()
            .map(|cell| (cell.name, cell.row, cell.column, cell.span))
            .collect()
    }

    #[test]
    fn the_defaults_show_the_network_and_bluetooth_side_by_side_and_do_not_disturb_across() {
        let data = Data::default();
        assert_eq!(
            names(&data),
            vec![
                ("network", 0, 0, 1),
                ("bluetooth", 0, 1, 1),
                ("dnd", 1, 0, 2)
            ]
        );
    }

    #[test]
    fn do_not_disturb_and_night_light_share_a_row_when_both_show() {
        let mut data = Data::default();
        data.shown.night_light = true;
        assert_eq!(
            names(&data),
            vec![
                ("network", 0, 0, 1),
                ("bluetooth", 0, 1, 1),
                ("dnd", 1, 0, 1),
                ("nightLight", 1, 1, 1)
            ]
        );
    }

    #[test]
    fn a_wide_tile_starts_a_new_row_and_the_vpn_needs_a_row_to_show() {
        let mut data = Data::default();
        data.shown.power = true;
        data.shown.awake = true;
        data.vpns.push(Vpn::plain("x", "x", "", false, true));
        assert_eq!(
            names(&data),
            vec![
                ("network", 0, 0, 1),
                ("bluetooth", 0, 1, 1),
                ("vpn", 1, 0, 2),
                ("dnd", 2, 0, 2),
                ("power", 3, 0, 2),
                ("awake", 4, 0, 2)
            ]
        );
    }

    #[test]
    fn keep_awake_shows_while_on_even_when_not_chosen() {
        let data = Data {
            awake: true,
            ..Data::default()
        };
        assert!(visible(&data, "awake"));
    }

    fn saved(version: i64, groups: &[(&str, &[&str])]) -> ControlLayout {
        ControlLayout {
            version,
            groups: groups
                .iter()
                .map(|(name, members)| {
                    (
                        (*name).to_owned(),
                        members.iter().map(|id| (*id).to_owned()).collect(),
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn no_saved_layout_is_the_default_grouping() {
        assert_eq!(Groups::from_config(None), Groups::default());
        assert_eq!(Groups::default().sections, SECTIONS);
        assert_eq!(Groups::default().header, HEADER);
        assert_eq!(Groups::default().audio, AUDIO);
    }

    #[test]
    fn a_layout_that_is_not_version_1_is_not_used() {
        let layout = saved(0, &[("control-centre", &["controls-tiles"])]);
        assert_eq!(Groups::from_config(Some(&layout)), Groups::default());
    }

    #[test]
    fn a_saved_layout_orders_and_hides_the_sections_and_members() {
        let layout = saved(
            1,
            &[
                ("control-centre", &["controls-tiles", "controls-header"]),
                ("controls-header", &["control-lock", "control-account"]),
                ("controls-audio", &["control-microphone"]),
            ],
        );
        let groups = Groups::from_config(Some(&layout));
        assert_eq!(groups.sections, ["controls-tiles", "controls-header"]);
        assert_eq!(groups.header, ["control-lock", "control-account"]);
        assert_eq!(groups.audio, ["control-microphone"]);
        assert!(groups.has_section("controls-header"));
        assert!(!groups.has_section("controls-audio"));
    }

    #[test]
    fn a_group_the_layout_lacks_is_empty() {
        let layout = saved(1, &[("control-centre", &["controls-header"])]);
        let groups = Groups::from_config(Some(&layout));
        assert!(groups.header.is_empty() && groups.audio.is_empty());
    }

    #[test]
    fn a_tile_the_order_leaves_out_is_hidden() {
        let data = Data {
            order: vec!["network".into()],
            ..Data::default()
        };
        assert_eq!(names(&data), vec![("network", 0, 0, 1)]);
    }

    #[test]
    fn a_restricted_card_shows_only_the_network_do_not_disturb_and_power_mode() {
        let mut data = Data {
            restricted: true,
            awake: true,
            ..Data::default()
        };
        data.shown.night_light = true;
        data.shown.power = true;
        data.shown.awake = true;
        data.vpns.push(Vpn::plain("x", "x", "", false, true));
        assert_eq!(
            names(&data),
            vec![("network", 0, 0, 1), ("dnd", 1, 0, 2), ("power", 2, 0, 2)]
        );
    }
}
