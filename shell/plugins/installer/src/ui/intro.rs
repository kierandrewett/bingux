//! Welcome, Keyboard, Network and the computer name (`InstallerWelcomePage.qml`, `InstallerKeyboardPage.qml`,
//! `InstallerNetworkPage.qml`, `InstallerHostnamePage.qml`).

use bingux_ui::desktop::{
    KioskTone, desk_button, kiosk_field, kiosk_notice, kiosk_option, kiosk_scroll, kiosk_text,
};
use bingux_ui::embed::view::*;

use super::{Cx, GAP, column, row};
use crate::state::{KEYMAPS, LOCALES};
use crate::wizard::Msg;

/// The language. The rows fill the card's height, at most 64 px (times the scale) each (`InstallerWelcomePage.qml:15-21`).
pub fn welcome(cx: &Cx) -> Element {
    let (_, height) = cx.metrics.body(false, 0.0);
    let count = LOCALES.len() as f32;
    let fit = ((height - (count - 1.0) * 4.0) / count).floor();
    let row_height = 40.0_f32.max(cx.sc(64.0).min(fit));
    let mut rows = column(4.0);
    if !cx.w.start_error.is_empty() {
        rows = rows.child(kiosk_notice(
            KioskTone::Danger,
            "That did not work",
            cx.w.start_error.clone(),
            cx.ui,
        ));
    }
    for (index, choice) in LOCALES.iter().enumerate() {
        let selected = cx.w.state.locale == choice.locale;
        rows = rows.child(
            kiosk_option(choice.name, cx.ui, cx.send(Msg::Locale(index)))
                .selected(selected)
                .ticked(selected)
                .row_height_px(row_height),
        );
    }
    rows.into_element()
}

/// The keyboard layout, and a box to try it in. Nothing typed in the box is kept (`InstallerKeyboardPage.qml:39-45`).
pub fn keyboard(cx: &Cx) -> Element {
    let (width, _) = cx.metrics.body(false, 0.0);
    let half = (width - GAP) / 2.0;
    let mut grid = column(GAP);
    for pair in KEYMAPS.chunks(2) {
        let mut line = row(GAP);
        for (keymap, name) in pair {
            let selected = cx.w.state.keymap == *keymap;
            line = line.child(
                rect().width(Size::px(half)).child(
                    kiosk_option(*name, cx.ui, cx.send(Msg::Keymap(keymap)))
                        .row_height(60.0)
                        .selected(selected)
                        .ticked(selected),
                ),
            );
        }
        grid = grid.child(line);
    }
    column(cx.sc(14.0))
        .child(kiosk_text("Layout", cx.ui).size(15.0))
        .child(grid)
        .child(TryField { ui: cx.ui })
        .into_element()
}

/// The box that tries the layout: a field whose text is its own.
#[derive(PartialEq)]
struct TryField {
    ui: f32,
}

impl Component for TryField {
    fn render(&self) -> impl IntoElement {
        let mut text = use_state(String::new);
        kiosk_field(text.read().clone(), self.ui, move |typed: String| {
            text.set(typed)
        })
        .caption("Try the layout")
        .placeholder("Type here")
        .sizes(60.0, 24.0)
    }
}

/// Joining a network is optional: Wi-Fi and wired state come from `nmcli`.
pub fn network(cx: &Cx) -> Element {
    let network = &cx.w.network;
    let (width, height) = cx.metrics.body(false, 0.0);
    let mut body = column(cx.sc(10.0));
    if !network.wired.is_empty() {
        body = body.child(kiosk_notice(
            KioskTone::Info,
            network.wired.clone(),
            "",
            cx.ui,
        ));
    }
    if network.networks.is_empty() && network.status.is_empty() {
        body = body.child(kiosk_text("No Wi-Fi networks found yet.", cx.ui));
    }
    for wifi in &network.networks {
        body = body.child(
            kiosk_option(
                wifi.ssid.clone(),
                cx.ui,
                cx.send(Msg::SelectNetwork(wifi.ssid.clone())),
            )
            .row_height(64.0)
            .detail(wifi.detail())
            .selected(network.selected == wifi.ssid)
            .ticked(wifi.connected),
        );
    }
    if network.needs_password() {
        body = body.child(
            kiosk_field(
                network.password.clone(),
                cx.ui,
                cx.send_with(Msg::NetworkPassword),
            )
            .caption(format!("Password for {}", network.selected))
            .password()
            .sizes(60.0, 17.0)
            .on_submit(cx.send(Msg::Join)),
        );
    }
    let can_join = network.can_join();
    let join = network
        .selected_network()
        .is_some_and(|selected| !selected.connected)
        .then(|| desk_button("Join", cx.send(Msg::Join)).enabled(can_join));
    body = body.child(
        row(GAP)
            .main_align(Alignment::SpaceBetween)
            .child(desk_button("Refresh", cx.send(Msg::Refresh)).flat())
            .maybe_child(join),
    );
    if !network.status.is_empty() {
        body = body.child(kiosk_text(network.status.clone(), cx.ui).tone(
            if network.status_error {
                KioskTone::Danger
            } else {
                KioskTone::Text
            },
        ));
    }
    rect()
        .width(Size::px(width))
        .height(Size::px(height))
        .child(kiosk_scroll(body, cx.ui))
        .into_element()
}

/// The computer name, checked against the label rule of the plan.
pub fn hostname(cx: &Cx) -> Element {
    let error = cx.w.hostname_error();
    column(cx.sc(16.0))
        .child(
            kiosk_field(cx.w.state.hostname.clone(), cx.ui, cx.send_with(Msg::Hostname))
                .caption("Computer name")
                .placeholder("bingux")
                .invalid(!error.is_empty())
                .message(error)
                .max_length(63)
                .sizes(66.0, 28.0)
                .on_submit(cx.send(Msg::Primary)),
        )
        .child(kiosk_text(
            "Use letters, digits and hyphens: 1 to 63 characters. Start and end with a letter or digit.",
            cx.ui,
        ))
        .into_element()
}
