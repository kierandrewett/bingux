//! The pages behind the overview: network, Bluetooth, sound, display (`ControlCentreDetails.qml`), and VPN, power mode and
//! customise (`ControlCentreExtras.qml`). The power options page is [`super::session`].

use std::rc::Rc;

use bingux_ui::desktop::{
    ControlRow, StateTone, capped_scroll, control_row, control_switch, list_section, state_message,
};
use bingux_ui::embed::view::*;
use bingux_ui::prelude::{Ink, TextStyle};
use bingux_ui::style::{DESK_CAPTION, DeskPaint, Line, Paint, Tw, bg, border};

use super::{Actions, audio_tabs, failure, level_row, message, page_header, separator, session};
use crate::model::{BtDevice, Connection, Data, Page, Public, Radio, View, Wifi};

/// How tall the list of a page may grow before it scrolls: the card's most content height less what a page keeps around it.
pub const LIST_CAP: f32 = 560.0;

/// The page `page`, in its frame.
pub fn page(page: Page, data: &Data, view: &View, actions: &Rc<dyn Actions>) -> Element {
    if page == Page::Session {
        return session::page(&view.session, actions);
    }
    if page == Page::Vpn
        && let Some(state) = &view.tailscale
    {
        let fallback = crate::model::Vpn::plain("tailscale", "Tailscale", "", false, false);
        let vpn = crate::tailscale::row(&data.vpns).unwrap_or(&fallback);
        return super::tailscale::page(vpn, state, data, actions);
    }
    let back = {
        let actions = Rc::clone(actions);
        Rc::new(move || actions.page(None, false)) as Rc<dyn Fn()>
    };
    let (title, medium, back_label) = match page {
        Page::Network => ("Network", false, "Back to Control Centre"),
        Page::Bluetooth => ("Bluetooth", false, "Back to Control Centre"),
        Page::Audio => ("Sound", false, "Back to Control Centre"),
        Page::Display => ("Display", false, "Back to Control Centre"),
        Page::Vpn => ("VPN", true, "Back to Control Centre"),
        Page::Power => ("Power mode", true, "Back to Control Centre"),
        Page::Customise => ("Customise controls", true, "Back to Control Centre"),
        Page::Session => unreachable!("handled above"),
    };
    let trailing: Option<Element> = match page {
        Page::Network => {
            let toggle = Rc::clone(actions);
            let on = data.net.radio == Radio::Enabled;
            Some(
                control_switch(on, move |on: bool| toggle.wifi_power(on))
                    .enabled(data.net.radio != Radio::Unknown && !data.net.radio_busy)
                    .into_element(),
            )
        }
        Page::Bluetooth => {
            let toggle = Rc::clone(actions);
            Some(
                control_switch(data.bluetooth.powered, move |on: bool| {
                    toggle.bluetooth_power(on)
                })
                .enabled(data.bluetooth.adapter)
                .into_element(),
            )
        }
        _ => None,
    };
    let mut column = rect()
        .width(Size::fill())
        .spacing(12.0)
        .child(page_header(title, medium, back_label, back, trailing));
    if page == Page::Customise {
        let tokens = bingux_ui::surface::tokens_now();
        column = column.child(
            DESK_CAPTION
                .paragraph(
                    &tokens,
                    "Choose the controls to show. Adding a control does not turn it on.",
                )
                .width(Size::fill()),
        );
    }
    if page == Page::Audio {
        column = column
            .child(audio_tabs(view.input, actions))
            .child(level_row(
                if view.input {
                    &data.input
                } else {
                    &data.output
                },
                view.input,
                false,
                actions,
            ));
    }
    let sections = match page {
        Page::Network => network(data, actions),
        Page::Bluetooth => bluetooth(data, actions),
        Page::Audio => audio(data, view.input, actions),
        Page::Display => vec![message(
            "Adjust brightness, resolution and connected screens in Display settings.",
        )],
        Page::Vpn => vpn(data, view, actions),
        Page::Power => power(data, actions),
        Page::Customise => customise(data, actions),
        Page::Session => Vec::new(),
    };
    let error = (page == Page::Network && !data.net.error.is_empty())
        .then(|| failure(data.net.error.clone()).into_element());
    // The details pages (`ControlCentreDetails.qml`) space their sections 12 px apart and leave 8 px under the last; the extras
    // pages (`ControlCentreExtras.qml`) space their rows 4 px apart and leave nothing.
    let details = matches!(
        page,
        Page::Network | Page::Bluetooth | Page::Audio | Page::Display
    );
    let list: Element = if sections.is_empty() && error.is_none() {
        // A list with no rows (no power profiles) is as tall as its content: nothing.
        rect().width(Size::fill()).into_element()
    } else {
        capped_scroll(
            rect()
                .width(Size::fill())
                .spacing(if details { 12.0 } else { 4.0 })
                .children(sections)
                .maybe_child(error),
            LIST_CAP,
        )
        .tail(if details { 8.0 } else { 0.0 })
        .into_element()
    };
    column = column.child(list);
    if let Some((label, panel)) = footer(page) {
        let open = Rc::clone(actions);
        column = column.child(separator(0.4)).child(
            control_row(label)
                .chevron()
                .on_press(move |()| open.settings(panel)),
        );
    }
    column.into_element()
}

/// The footer row of a page: its label and the Settings panel it opens.
fn footer(page: Page) -> Option<(&'static str, &'static str)> {
    match page {
        Page::Network => Some(("Network settings\u{2026}", "network")),
        Page::Bluetooth => Some(("Bluetooth settings\u{2026}", "bluetooth")),
        Page::Audio => Some(("Sound settings\u{2026}", "sound")),
        Page::Display => Some(("Display settings\u{2026}", "display")),
        Page::Vpn => Some(("Network settings\u{2026}", "network")),
        Page::Power => Some(("Power settings\u{2026}", "power")),
        _ => None,
    }
}

/// The connections the network page lists, in the three groups of `networkSections`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkSections {
    pub current: Vec<Connection>,
    pub nearby: Vec<Wifi>,
    pub other: Vec<Connection>,
}

/// `ControlCentreModel.js: networkSections`: physical connections split into the one in use and the saved rest, and the
/// networks in range that no connection in use already covers.
pub fn network_sections(connections: &[Connection], wireless: &[Wifi]) -> NetworkSections {
    let physical: Vec<&Connection> = connections
        .iter()
        .filter(|connection| {
            [
                "802-3-ethernet",
                "802-11-wireless",
                "gsm",
                "cdma",
                "bluetooth",
            ]
            .contains(&connection.kind.as_str())
        })
        .collect();
    let current: Vec<Connection> = physical
        .iter()
        .filter(|connection| connection.connected)
        .map(|connection| (*connection).clone())
        .collect();
    let nearby = wireless
        .iter()
        .filter(|network| {
            !network.connected
                && !current.iter().any(|connection| {
                    connection.kind == "802-11-wireless" && connection.name == network.name
                })
        })
        .cloned()
        .collect();
    let other = physical
        .iter()
        .filter(|connection| !connection.connected)
        .map(|connection| (*connection).clone())
        .collect();
    NetworkSections {
        current,
        nearby,
        other,
    }
}

/// The icon of a connection (`connectionIcon`).
pub fn connection_icon(connection: &Connection) -> &'static str {
    match connection.kind.as_str() {
        "802-11-wireless" => "network-wireless-symbolic",
        "vpn" | "wireguard" | "tun" => "network-vpn-symbolic",
        _ => "network-wired-symbolic",
    }
}

/// The title of a connection (`connectionName`).
pub fn connection_name(connection: &Connection) -> String {
    if connection.connected && connection.kind == "802-3-ethernet" {
        "Ethernet".to_owned()
    } else if connection.name == "tailscale0" {
        "Tailscale".to_owned()
    } else {
        connection.name.clone()
    }
}

/// The icon of a Bluetooth device (`bluetoothIcon`): BlueZ's name when the set has it, else the Bluetooth glyph.
pub fn bluetooth_icon(icon: &str) -> String {
    let name = icon.trim_end_matches("-symbolic");
    const KNOWN: [&str; 15] = [
        "audio-headset",
        "audio-headphones",
        "audio-card",
        "audio-speakers",
        "input-keyboard",
        "input-mouse",
        "input-gaming",
        "input-tablet",
        "input-touchpad",
        "computer",
        "phone",
        "tablet",
        "printer",
        "camera-photo",
        "camera-video",
    ];
    if KNOWN.contains(&name) {
        format!("{name}-symbolic")
    } else {
        "bluetooth-active-symbolic".to_owned()
    }
}

fn signal_icon(signal: u8) -> String {
    let word = if signal > 75 {
        "excellent"
    } else if signal > 50 {
        "good"
    } else if signal > 25 {
        "ok"
    } else {
        "weak"
    };
    format!("network-wireless-signal-{word}-symbolic")
}

fn connection_row(connection: &Connection, data: &Data, actions: &Rc<dyn Actions>) -> ControlRow {
    let wifi = connection.kind == "802-11-wireless";
    let pending = data
        .net
        .pending
        .as_ref()
        .filter(|(uuid, _)| *uuid == connection.uuid);
    let subtitle = match pending {
        Some((_, true)) => "Connecting\u{2026}".to_owned(),
        Some((_, false)) => "Disconnecting\u{2026}".to_owned(),
        None if connection.connected && connection.kind == "802-3-ethernet" => {
            format!("{} \u{b7} Connected", connection.name)
        }
        None if connection.connected => "Connected".to_owned(),
        None => String::new(),
    };
    let uuid = connection.uuid.clone();
    let on_press = Rc::clone(actions);
    let on_action = Rc::clone(actions);
    let (press_uuid, action_uuid) = (uuid.clone(), uuid);
    let connected = connection.connected;
    let mut row = control_row(connection_name(connection))
        .subtitle(subtitle)
        .icon(connection_icon(connection))
        .selected(connected)
        .enabled(data.net.pending.is_none() && (!wifi || data.net.radio != Radio::Disabled))
        .on_press(move |()| {
            if !connected {
                on_press.connection(&press_uuid, true);
            }
        });
    if connected {
        row = row.badge().surface().action("Disconnect", move |()| {
            on_action.connection(&action_uuid, false)
        });
    } else {
        row = row.chevron();
    }
    row
}

fn network(data: &Data, actions: &Rc<dyn Actions>) -> Vec<Element> {
    let sections = network_sections(&data.net.connections, &data.net.wifi);
    let mut out: Vec<Element> = Vec::new();
    if !sections.current.is_empty() {
        out.push(
            list_section(
                "Connected",
                sections
                    .current
                    .iter()
                    .map(|connection| connection_row(connection, data, actions).into_element())
                    .collect(),
            )
            .into_element(),
        );
    }
    if data.net.radio == Radio::Disabled {
        let on = Rc::clone(actions);
        out.push(
            control_row("Wi-Fi is off")
                .subtitle(if data.net.radio_busy {
                    "Turning on Wi-Fi\u{2026}"
                } else {
                    "Turn it on to find and connect to networks"
                })
                .icon("network-wireless-disabled-symbolic")
                .action(
                    if data.net.radio_busy {
                        "Turning on\u{2026}"
                    } else {
                        "Turn on"
                    },
                    move |()| on.wifi_power(true),
                )
                .enabled(!data.net.radio_busy)
                .into_element(),
        );
    }
    let has_wifi_profile = data
        .net
        .connections
        .iter()
        .any(|connection| connection.kind == "802-11-wireless");
    if !sections.nearby.is_empty() || has_wifi_profile {
        let mut rows: Vec<Element> = sections
            .nearby
            .iter()
            .map(|network| {
                let open = Rc::clone(actions);
                control_row(network.name.clone())
                    .subtitle(if network.security == "Open" {
                        "Open network".to_owned()
                    } else {
                        format!("Secured \u{b7} {}", network.security)
                    })
                    .icon(signal_icon(network.signal))
                    .chevron()
                    .on_press(move |()| open.settings("network"))
                    .into_element()
            })
            .collect();
        if sections.nearby.is_empty() {
            rows.push(
                if data.net.scanning {
                    state_message(StateTone::Neutral, "", "Looking for networks\u{2026}").loading()
                } else {
                    state_message(
                        StateTone::Neutral,
                        "network-wireless-symbolic",
                        "No other networks nearby",
                    )
                }
                .into_element(),
            );
        }
        out.push(list_section("Wi-Fi networks", rows).into_element());
    }
    if !sections.other.is_empty() {
        out.push(
            list_section(
                "Saved networks",
                sections
                    .other
                    .iter()
                    .map(|connection| connection_row(connection, data, actions).into_element())
                    .collect(),
            )
            .into_element(),
        );
    }
    if data.net.loading_connections && data.net.connections.is_empty() {
        out.push(
            state_message(StateTone::Neutral, "", "Loading connections\u{2026}")
                .loading()
                .into_element(),
        );
    }
    if !data.net.loading_connections && sections.current.is_empty() {
        out.push(
            state_message(
                StateTone::Neutral,
                "network-offline-symbolic",
                "No active network connection",
            )
            .into_element(),
        );
    }
    out
}

fn bluetooth_row(device: &BtDevice, actions: &Rc<dyn Actions>) -> Element {
    let toggle = Rc::clone(actions);
    let (mac, connected) = (device.mac.clone(), device.connected);
    control_row(device.name.clone())
        .subtitle(match device.busy {
            Some(true) => "Connecting\u{2026}",
            Some(false) => "Disconnecting\u{2026}",
            None if device.connected => "Connected",
            None => "",
        })
        .selected(device.connected)
        .enabled(device.busy.is_none())
        .icon(bluetooth_icon(&device.icon))
        .on_press(move |()| toggle.bluetooth_device(&mac, !connected))
        .into_element()
}

fn bluetooth(data: &Data, actions: &Rc<dyn Actions>) -> Vec<Element> {
    let bt = &data.bluetooth;
    if !bt.adapter || !bt.powered {
        return vec![
            state_message(
                StateTone::Neutral,
                "bluetooth-disabled-symbolic",
                if bt.adapter {
                    "Bluetooth is off"
                } else {
                    "Bluetooth is unavailable"
                },
            )
            .into_element(),
        ];
    }
    let mut mine: Vec<&BtDevice> = bt
        .devices
        .iter()
        .filter(|device| device.paired || device.connected)
        .collect();
    mine.sort_by_key(|device| !device.connected);
    let nearby: Vec<&BtDevice> = bt
        .devices
        .iter()
        .filter(|device| !device.paired && !device.connected)
        .collect();
    let mut mine_rows: Vec<Element> = mine
        .iter()
        .map(|device| bluetooth_row(device, actions))
        .collect();
    if mine.is_empty() {
        mine_rows.push(message("No paired devices"));
    }
    let search = Rc::clone(actions);
    let mut nearby_rows: Vec<Element> = vec![
        control_row(if bt.discovering {
            "Stop searching"
        } else {
            "Search for devices"
        })
        .icon(if bt.discovering {
            "process-stop-symbolic"
        } else {
            "view-refresh-symbolic"
        })
        .on_press(move |()| search.bluetooth_search())
        .into_element(),
    ];
    for device in &nearby {
        let (press, action) = (Rc::clone(actions), Rc::clone(actions));
        nearby_rows.push(
            control_row(device.name.clone())
                .icon(bluetooth_icon(&device.icon))
                .action("Pair\u{2026}", move |()| action.settings("bluetooth"))
                .on_press(move |()| press.settings("bluetooth"))
                .into_element(),
        );
    }
    if nearby.is_empty() {
        nearby_rows.push(
            if bt.discovering {
                state_message(StateTone::Neutral, "", "Searching for devices\u{2026}").loading()
            } else {
                state_message(StateTone::Neutral, "", "No nearby devices found")
            }
            .into_element(),
        );
    }
    vec![
        list_section("My devices", mine_rows).into_element(),
        list_section("Nearby devices", nearby_rows).into_element(),
    ]
}

fn audio(data: &Data, input: bool, actions: &Rc<dyn Actions>) -> Vec<Element> {
    let devices = if input { &data.inputs } else { &data.outputs };
    let icon = if input {
        "audio-input-microphone-symbolic"
    } else {
        "audio-speakers-symbolic"
    };
    let mut rows: Vec<Element> = devices
        .iter()
        .map(|device| {
            let pick = Rc::clone(actions);
            let id = device.id;
            control_row(device.title.clone())
                .icon(icon)
                .selected(device.default)
                .on_press(move |()| pick.select_device(input, id))
                .into_element()
        })
        .collect();
    if devices.is_empty() {
        rows.push(
            state_message(
                StateTone::Neutral,
                icon,
                if input {
                    "No microphones"
                } else {
                    "No output devices"
                },
            )
            .into_element(),
        );
    }
    vec![
        list_section(
            if input {
                "Use microphone"
            } else {
                "Play sound through"
            },
            rows,
        )
        .into_element(),
    ]
}

fn vpn(data: &Data, view: &View, actions: &Rc<dyn Actions>) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for vpn in &data.vpns {
        let toggle = Rc::clone(actions);
        let (id, connected) = (vpn.id.clone(), vpn.connected);
        let mut row = control_row(vpn.name.clone())
            .subtitle(vpn.subtitle.clone())
            .icon("network-vpn-symbolic")
            .passive()
            .selected(vpn.connected)
            .toggle(vpn.connected, move |_: bool| toggle.vpn(&id, !connected))
            .toggle_enabled(vpn.can_toggle && data.ready && !data.busy);
        if vpn.id == "tailscale" {
            let open = Rc::clone(actions);
            row = row
                .chevron()
                .on_navigate(move |()| open.tailscale_open(true));
        }
        out.push(row.into_element());
    }
    let details = Rc::clone(actions);
    let open = view.details_open;
    out.push(
        control_row("Connection details")
            .subtitle(match &data.public {
                Public::Busy => "Checking public connection\u{2026}".to_owned(),
                Public::Ready { ip, .. } => ip.clone(),
                _ => "Show current IP, provider and region".to_owned(),
            })
            .icon("network-wired-symbolic")
            .chevron()
            .rotation(if open { 90.0 } else { 0.0 })
            .on_press(move |()| details.public_details(!open))
            .into_element(),
    );
    if open {
        out.push(public_details(&data.public));
    }
    if data.vpns.is_empty() {
        out.push(
            state_message(
                StateTone::Neutral,
                "network-vpn-symbolic",
                "No VPN connections",
            )
            .detail("Add one in Network settings.")
            .into_element(),
        );
    }
    out
}

/// The expanded card of the public address (`ControlCentreExtras.qml:162-250`).
fn public_details(public: &Public) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    let small = TextStyle {
        ink: Ink::Desk(DeskPaint::Text),
        ..DESK_CAPTION
    };
    let line = |label: &str, value: String| {
        rect()
            .horizontal()
            .content(Content::Flex)
            .width(Size::fill())
            .spacing(16.0)
            .child(DESK_CAPTION.label(&tokens, label.to_owned()))
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .horizontal()
                    .main_align(Alignment::End)
                    .child(small.label(&tokens, value).max_lines(1)),
            )
    };
    let unavailable = |text: &str| {
        if text.is_empty() {
            "Unavailable".to_owned()
        } else {
            text.to_owned()
        }
    };
    let body: Element = match public {
        Public::Busy => DESK_CAPTION
            .label(&tokens, "Looking up public connection\u{2026}")
            .into_element(),
        Public::Ready {
            ip,
            provider,
            country,
            region,
        } => rect()
            .width(Size::fill())
            .spacing(5.0)
            .child(line("Current IP", unavailable(ip)))
            .child(line("ISP / Provider", unavailable(provider)))
            .child(line(
                "Country / Region",
                unavailable(
                    &[country.as_str(), region.as_str()]
                        .iter()
                        .filter(|part| !part.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(" \u{b7} "),
                ),
            ))
            .into_element(),
        Public::Error(error) => failure(if error.is_empty() {
            "Could not load public connection details.".to_owned()
        } else {
            error.clone()
        })
        .into_element(),
        Public::Idle => DESK_CAPTION
            .label(
                &tokens,
                "Public address lookup is off. Enable privacy.public_ip_lookup in bingux.toml.",
            )
            .into_element(),
    };
    rect()
        .width(Size::fill())
        .margin((0.0, 8.0, 0.0, 8.0))
        .padding(10.0)
        .corner_radius(CornerRadius::new_all(10.0))
        .tw(
            &tokens,
            &[
                bg(Paint::Desk(DeskPaint::Elevated)),
                border(Line::Edge(Paint::Desk(DeskPaint::Outline))),
            ],
        )
        .child(body)
        .into_element()
}

fn power(data: &Data, actions: &Rc<dyn Actions>) -> Vec<Element> {
    data.power
        .profiles
        .iter()
        .map(|profile| {
            let pick = Rc::clone(actions);
            let name = profile.clone();
            control_row(match profile.as_str() {
                "power-saver" => "Power Saver",
                "performance" => "Performance",
                _ => "Balanced",
            })
            .icon(format!("power-profile-{profile}-symbolic"))
            .selected(*profile == data.power.profile)
            .enabled(!data.busy)
            .on_press(move |()| pick.power_profile(&name))
            .into_element()
        })
        .collect()
}

fn customise(data: &Data, actions: &Rc<dyn Actions>) -> Vec<Element> {
    let choices: [(&str, &str, &str, bool, bool); 5] = [
        ("vpn", "VPN", "network-vpn-symbolic", true, data.shown.vpn),
        (
            "dnd",
            "Do Not Disturb",
            "notifications-disabled-symbolic",
            data.dnd_available,
            data.shown.dnd,
        ),
        (
            "nightLight",
            "Night Light",
            "night-light-symbolic",
            data.night.available,
            data.shown.night_light,
        ),
        (
            "power",
            "Power mode",
            "power-profile-balanced-symbolic",
            data.power.available,
            data.shown.power,
        ),
        (
            "awake",
            "Keep Awake",
            "display-brightness-symbolic",
            data.awake_available,
            data.shown.awake,
        ),
    ];
    choices
        .into_iter()
        .map(|(id, title, icon, available, shown)| {
            let toggle = Rc::clone(actions);
            control_row(title)
                .subtitle(if available {
                    ""
                } else {
                    "Unavailable on this device"
                })
                .icon(icon)
                .passive()
                .selected(shown)
                .toggle(shown, move |on: bool| toggle.show_control(id, on))
                .toggle_enabled(available || shown)
                .into_element()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(kind: &str, name: &str, connected: bool) -> Connection {
        Connection {
            uuid: name.to_owned(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            connected,
        }
    }

    fn wifi(name: &str, connected: bool) -> Wifi {
        Wifi {
            name: name.to_owned(),
            connected,
            signal: 60,
            security: "WPA2".to_owned(),
        }
    }

    #[test]
    fn the_connection_in_use_is_not_offered_again_as_nearby() {
        let sections = network_sections(
            &[
                connection("802-11-wireless", "Home", true),
                connection("802-11-wireless", "Cafe", false),
                connection("vpn", "Work", false),
            ],
            &[
                wifi("Home", true),
                wifi("Cafe", false),
                wifi("Neighbour", false),
            ],
        );
        assert_eq!(sections.current.len(), 1);
        assert_eq!(
            sections
                .nearby
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Cafe", "Neighbour"]
        );
        assert_eq!(
            sections.other.len(),
            1,
            "a VPN is not a physical connection"
        );
    }

    #[test]
    fn a_connected_cable_is_called_ethernet_and_tailscale_has_a_capital() {
        assert_eq!(
            connection_name(&connection("802-3-ethernet", "Wired 1", true)),
            "Ethernet"
        );
        assert_eq!(
            connection_name(&connection("802-3-ethernet", "Wired 1", false)),
            "Wired 1"
        );
        assert_eq!(
            connection_name(&connection("tun", "tailscale0", true)),
            "Tailscale"
        );
    }

    #[test]
    fn a_bluetooth_device_keeps_its_icon_only_when_the_set_has_it() {
        assert_eq!(bluetooth_icon("audio-headset"), "audio-headset-symbolic");
        assert_eq!(
            bluetooth_icon("audio-headset-symbolic"),
            "audio-headset-symbolic"
        );
        assert_eq!(bluetooth_icon("modem"), "bluetooth-active-symbolic");
    }
}
