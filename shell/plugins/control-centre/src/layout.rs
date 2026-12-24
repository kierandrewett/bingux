//! Which tiles show and where they sit (`ControlCentreOverview.qml:155-212`).
//!
//! The tiles flow in two columns in the order of `desktop.controlOrder`. A tile is visible when the order names it and its
//! own condition holds; the VPN, power and keep-awake tiles span both columns, and Do Not Disturb and Night Light span one
//! column when both show and both otherwise.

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
            vec![
                ("network", 0, 0, 1),
                ("dnd", 1, 0, 2),
                ("power", 2, 0, 2)
            ]
        );
    }
}
