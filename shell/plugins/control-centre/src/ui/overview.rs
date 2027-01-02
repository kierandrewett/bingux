//! The overview (`ControlCentreOverview.qml`): the header, the two volume rows, the tiles, the media card and the button that
//! opens the customise page, 12 px apart.
//!
//! The layout editor of the QML is not ported: it has no way to be turned on in the QML either (`DesktopEditing.editor` is never
//! set). What it saved is read: the sections and the header and volume members of `desktop.control_layout` and the tiles of
//! `desktop.control_order` (`layout::Groups`). A widget the layout places in the bar or the sidebar (`desktop.layout`) is not.

use std::rc::Rc;

use bingux_ui::desktop::{
    CompactMediaState, ControlRow, RowShape, compact_media_card, control_row, desk_button,
    desk_icon_button,
};
use bingux_ui::embed::view::*;
use bingux_ui::style::Dim;

use super::{Actions, failure, level_row, separator};
use crate::layout::{self, Cell};
use crate::model::{Data, Page, PowerModes};

/// The overview's content: the sections `desktop.controlLayout` names, in its order (`ControlCentreOverview.qml:33-38`, each
/// section at `sectionRow(id)`). The default layout is the header, the volume rows, the divider, the tiles, the media card and
/// the customise button.
pub fn overview(data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let mut content = rect().width(Size::fill()).spacing(12.0);
    for section in &data.groups.sections {
        content = match section.as_str() {
            "controls-header" => content.child(header(data, actions)),
            "controls-audio" => content.maybe_child(audio(data, actions)),
            "control-divider" => content.child(separator(0.5)),
            "controls-tiles" => content.child(tiles(data, actions)),
            "control-media" => {
                content.maybe_child((!data.restricted).then(|| media(data, actions)))
            }
            "control-customise" => {
                content.maybe_child((!data.restricted).then(|| customise(actions)))
            }
            // A name the card does not draw (an extension's widget) takes no row.
            _ => content,
        };
    }
    content
        .maybe_child((!data.error.is_empty()).then(|| failure(data.error.clone())))
        .into_element()
}

/// The two volume rows the layout keeps, in its order (`controls-audio`, `ControlCentreOverview.qml:317-346`).
fn audio(data: &Data, actions: &Rc<dyn Actions>) -> Option<Element> {
    let rows: Vec<Element> = data
        .groups
        .audio
        .iter()
        .filter_map(|id| match id.as_str() {
            "control-volume" => Some(level_row(&data.output, false, true, actions)),
            "control-microphone" => Some(level_row(&data.input, true, true, actions)),
            _ => None,
        })
        .collect();
    (!rows.is_empty()).then(|| {
        rect()
            .width(Size::fill())
            .spacing(12.0)
            .children(rows)
            .into_element()
    })
}

/// The account, the battery, Settings, Power options and Lock the layout keeps, in its order, with the flexible space where it
/// stands (`ControlCentreOverview.qml:213-297`).
fn header(data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let members: Vec<Element> = data
        .groups
        .header
        .iter()
        .filter_map(|id| header_member(id, data, actions))
        .collect();
    rect()
        .horizontal()
        .content(Content::Flex)
        .width(Size::fill())
        .height(Size::px(32.0))
        .cross_align(Alignment::Center)
        .spacing(8.0)
        .children(members)
        .into_element()
}

fn header_member(id: &str, data: &Data, actions: &Rc<dyn Actions>) -> Option<Element> {
    let act = Rc::clone(actions);
    // A restricted card (the greeter's) keeps no entry that opens the account, Settings or the lock.
    if data.restricted && matches!(id, "control-account" | "control-settings" | "control-lock") {
        return None;
    }
    Some(match id {
        "control-account" => {
            desk_icon_button("avatar-default-symbolic", "User account", move |()| {
                act.settings("users")
            })
            .picture(data.account_image.clone())
            .into_element()
        }
        "control-header-space" => rect()
            .width(Size::flex(1.0))
            .height(Size::px(32.0))
            .into_element(),
        "control-battery" => data.battery.present.then(|| {
            desk_button(data.battery.label(), move |()| {
                act.page(Some(Page::Power), false)
            })
            .icon(data.battery.icon())
            .flat()
            .short()
            .into_element()
        })?,
        "control-settings" => {
            desk_icon_button("preferences-system-symbolic", "Settings", move |()| {
                act.settings("")
            })
            .into_element()
        }
        "control-session" => {
            desk_icon_button("system-shutdown-symbolic", "Power options", move |()| {
                act.page(Some(Page::Session), false)
            })
            .into_element()
        }
        "control-lock" => {
            desk_icon_button("network-wireless-encrypted-symbolic", "Lock", move |()| {
                act.lock()
            })
            .into_element()
        }
        _ => return None,
    })
}

/// The tiles in their two columns.
fn tiles(data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let cells = layout::cells(data);
    let rows = cells
        .iter()
        .map(|cell| cell.row)
        .max()
        .map_or(0, |last| last + 1);
    let mut column = rect().width(Size::fill()).spacing(8.0);
    for row in 0..rows {
        let mut line = rect()
            .horizontal()
            .content(Content::Flex)
            .width(Size::fill())
            .spacing(8.0);
        for cell in cells.iter().filter(|cell| cell.row == row) {
            let width = if cell.span == 2 {
                Size::fill()
            } else {
                Size::flex(1.0)
            };
            line = line.child(rect().width(width).child(tile(*cell, data, actions)));
        }
        // A tile alone in its row keeps the width of one column.
        if cells.iter().filter(|cell| cell.row == row).count() == 1
            && cells.iter().any(|cell| cell.row == row && cell.span == 1)
        {
            line = line.child(rect().width(Size::flex(1.0)));
        }
        column = column.child(line);
    }
    column.into_element()
}

fn power_subtitle(power: &PowerModes) -> &'static str {
    if !power.available {
        return "Unavailable";
    }
    match power.profile.as_str() {
        "power-saver" => "Power Saver",
        "performance" => "Performance",
        _ => "Balanced",
    }
}

/// One tile (`ControlCentreOverview.qml:355-473`).
fn tile(cell: Cell, data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let open = |page: Page| {
        let actions = Rc::clone(actions);
        move |()| actions.page(Some(page), false)
    };
    let row: ControlRow = match cell.name {
        "network" => control_row(data.link.title())
            .subtitle(data.link.subtitle())
            .icon(data.link.icon())
            .shape(RowShape::Tile)
            .passive()
            .chevron()
            .selected(data.link.connected())
            .on_navigate(open(Page::Network)),
        "bluetooth" => {
            let toggle = Rc::clone(actions);
            let subtitle = if !data.bluetooth.adapter {
                "Unavailable"
            } else if data.bluetooth.powered {
                "On"
            } else {
                "Off"
            };
            control_row("Bluetooth")
                .subtitle(subtitle)
                .icon("bluetooth-active-symbolic")
                .shape(RowShape::Tile)
                .passive()
                .chevron()
                .enabled(data.bluetooth.adapter)
                .toggle(data.bluetooth.powered, move |on: bool| {
                    toggle.bluetooth_power(on)
                })
                .toggle_enabled(data.bluetooth.adapter)
                .selected(data.bluetooth.powered)
                .on_navigate(open(Page::Bluetooth))
        }
        "vpn" => {
            let connected: Vec<&str> = data
                .vpns
                .iter()
                .filter(|vpn| vpn.connected)
                .map(|vpn| vpn.name.as_str())
                .collect();
            control_row("VPN")
                .subtitle(if connected.is_empty() {
                    "Disconnected".to_owned()
                } else {
                    connected.join(", ")
                })
                .icon("network-vpn-symbolic")
                .surface()
                .passive()
                .chevron()
                .selected(!connected.is_empty())
                .on_navigate(open(Page::Vpn))
        }
        "dnd" => {
            let toggle = Rc::clone(actions);
            let row = control_row("Do Not Disturb")
                .icon("notifications-disabled-symbolic")
                .passive()
                .toggle(data.dnd, move |on: bool| toggle.dnd(on))
                .toggle_enabled(data.dnd_available && !data.busy)
                .selected(data.dnd);
            row.shape(RowShape::CompactTile)
        }
        "nightLight" => {
            let toggle = Rc::clone(actions);
            let subtitle = if !data.night.available {
                "Unavailable"
            } else if data.night.enabled && !data.night.active {
                "Scheduled"
            } else {
                ""
            };
            let row = control_row("Night Light")
                .subtitle(subtitle)
                .icon("night-light-symbolic")
                .passive()
                .toggle(data.night.enabled, move |on: bool| toggle.night_light(on))
                .toggle_enabled(data.night.available && !data.busy)
                .selected(data.night.enabled);
            row.shape(RowShape::CompactTile)
        }
        "power" => control_row("Power mode")
            .subtitle(power_subtitle(&data.power))
            .icon("power-profile-balanced-symbolic")
            .surface()
            .passive()
            .chevron()
            .enabled(data.power.available)
            .on_navigate(open(Page::Power)),
        _ => {
            let toggle = Rc::clone(actions);
            control_row("Keep Awake")
                .subtitle(if data.awake { "Until sign out" } else { "" })
                .icon("display-brightness-symbolic")
                .surface()
                .passive()
                .toggle(data.awake, move |_: bool| toggle.awake())
                .toggle_enabled(data.awake_available)
                .selected(data.awake)
        }
    };
    row.into_element()
}

/// The media card (`ControlCentreMedia.qml`).
fn media(data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let act = Rc::clone(actions);
    let state = data
        .player()
        .map(|player| CompactMediaState {
            title: player.title.clone(),
            artist: player.artist.clone(),
            identity: player.identity.clone(),
            art: player.art.clone(),
            playing: player.playing,
            position: player.position,
            length: player.length,
            can_play: player.can_play,
            can_previous: player.can_previous,
            can_next: player.can_next,
            can_seek: player.can_seek,
        })
        .unwrap_or_default();
    let players = data.players.len();
    let index = data
        .player()
        .and_then(|selected| {
            data.players
                .iter()
                .position(|player| player.id == selected.id)
        })
        .unwrap_or(0);
    compact_media_card(state, move |action| act.media(action))
        .players(players, index)
        .into_element()
}

/// "Customise controls…", flat and at the right (`ControlCentreOverview.qml:495-520`).
fn customise(actions: &Rc<dyn Actions>) -> Element {
    let open = Rc::clone(actions);
    rect()
        .horizontal()
        .width(Size::fill())
        .main_align(Alignment::End)
        .child(
            desk_button("Customise controls...", move |()| {
                open.page(Some(Page::Customise), false)
            })
            .flat()
            .height(Dim::Box7),
        )
        .into_element()
}
