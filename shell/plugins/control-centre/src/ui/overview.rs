//! The overview (`ControlCentreOverview.qml`): the header, the two volume rows, the tiles, the media card and the button that
//! opens the customise page, 12 px apart.
//!
//! The layout editor of the QML is not ported: it has no way to be turned on in the QML either (`DesktopEditing.editor` is never
//! set), so the card keeps the default sections and the tile placement of `desktop.controlOrder`.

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

/// The overview's content.
pub fn overview(data: &Data, actions: &Rc<dyn Actions>) -> Element {
    rect()
        .width(Size::fill())
        .spacing(12.0)
        .child(header(data, actions))
        .child(
            rect()
                .width(Size::fill())
                .spacing(12.0)
                .child(level_row(&data.output, false, true, actions))
                .child(level_row(&data.input, true, true, actions)),
        )
        .child(separator(0.5))
        .child(tiles(data, actions))
        .maybe_child((!data.restricted).then(|| media(data, actions)))
        .maybe_child((!data.restricted).then(|| customise(actions)))
        .maybe_child((!data.error.is_empty()).then(|| failure(data.error.clone())))
        .into_element()
}

/// The account, the battery, Settings, Power options and Lock (`ControlCentreOverview.qml:213-297`).
fn header(data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let (account, settings, session, lock, power) = (
        Rc::clone(actions),
        Rc::clone(actions),
        Rc::clone(actions),
        Rc::clone(actions),
        Rc::clone(actions),
    );
    rect()
        .horizontal()
        .content(Content::Flex)
        .width(Size::fill())
        .height(Size::px(32.0))
        .cross_align(Alignment::Center)
        .spacing(8.0)
        .maybe_child((!data.restricted).then(|| {
            desk_icon_button("avatar-default-symbolic", "User account", move |()| {
                account.settings("users")
            })
            .picture(data.account_image.clone())
        }))
        .child(rect().width(Size::flex(1.0)).height(Size::px(32.0)))
        .maybe_child(data.battery.present.then(|| {
            desk_button(data.battery.label(), move |()| {
                power.page(Some(Page::Power), false)
            })
            .icon(data.battery.icon())
            .flat()
            .short()
        }))
        .maybe_child((!data.restricted).then(|| {
            desk_icon_button("preferences-system-symbolic", "Settings", move |()| {
                settings.settings("")
            })
        }))
        .child(desk_icon_button(
            "system-shutdown-symbolic",
            "Power options",
            move |()| session.page(Some(Page::Session), false),
        ))
        .maybe_child((!data.restricted).then(|| {
            desk_icon_button(
                "network-wireless-encrypted-symbolic",
                "Lock",
                move |()| lock.lock(),
            )
        }))
        .into_element()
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
