//! The Tailscale page (`TailscalePage.qml`): the page behind the Tailscale row of the VPN page, 560 px high, with three tabs.
//!
//! Devices lists the tailnet's machines in a sortable table and the connection switch above it; Exit nodes shows the exit node
//! in use, the nodes that can be one (the tailnet's own and a provider's locations) and the choice to apply; Settings has the
//! four flags `tailscale set` takes. What the tabs list and in what order is [`crate::tailscale`].

use std::rc::Rc;

use bingux_ui::desktop::{
    TableColumn, Tone, control_row, desk_button, segment_rail, state_message, symbolic_icon,
    table_cell, table_header, table_row,
};
use bingux_ui::embed::view::*;
use bingux_ui::prelude::{Ink, TextStyle, menu_item, search_field};
use bingux_ui::style::{DESK_CAPTION, DESK_TEXT, DeskPaint, IconSize, Line, Paint, Tw, bg, border};

use super::{Actions, page_header};
use crate::model::{Data, Node, Vpn};
use crate::tailscale::{self, Pending, Source, State, Tab};

/// The page's height (`implicitHeight: 560`).
pub const HEIGHT: f32 = 560.0;
/// The card's content width: the table is as wide as it.
const WIDTH: f32 = super::CONTENT_WIDTH;
/// The rows of the devices table and of the exit nodes table.
const DEVICE_ROW: f32 = 34.0;
const EXIT_ROW: f32 = 56.0;

/// The page, with its header (the title and the back button).
pub fn page(vpn: &Vpn, state: &State, data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let back = {
        let actions = Rc::clone(actions);
        Rc::new(move || actions.tailscale_open(false)) as Rc<dyn Fn()>
    };
    rect()
        .width(Size::fill())
        .spacing(12.0)
        .child(page_header("Tailscale", true, "Back to VPN", back, None))
        .child(body(vpn, state, data, actions))
        .into_element()
}

fn editable(vpn: &Vpn, data: &Data) -> bool {
    data.ready && !data.busy && vpn.can_toggle
}

fn body(vpn: &Vpn, state: &State, data: &Data, actions: &Rc<dyn Actions>) -> Element {
    let editable = editable(vpn, data);
    let tabs = {
        let select = Rc::clone(actions);
        segment_rail(
            Tab::ALL
                .iter()
                .map(|tab| (tab.key().to_owned(), tab.title().to_owned()))
                .collect(),
            state.tab.key(),
            move |key: String| {
                if let Some(tab) = Tab::parse(&key) {
                    select.tailscale_edit(&|state| state.set_tab(tab));
                }
            },
        )
    };
    let mut column = rect()
        .width(Size::fill())
        .height(Size::px(HEIGHT))
        .content(Content::Flex)
        .spacing(8.0)
        .child(tabs);
    match state.tab {
        Tab::Settings => {
            column = column.child(settings(vpn, editable, actions));
        }
        Tab::Devices | Tab::Exit => {
            column = if state.tab == Tab::Exit {
                column.child(current_exit(vpn, editable, actions))
            } else {
                column.child(connection(vpn, editable, actions))
            };
            column = column.child(search(state, actions));
            if state.tab == Tab::Exit && vpn.nodes.iter().any(|node| !node.provider.is_empty()) {
                column = column.child(sources(state, actions));
            }
            column = column.child(table(vpn, state, editable, actions));
            if state.tab == Tab::Exit {
                column = column.child(footer(vpn, state, data, editable, actions));
            }
        }
    }
    column.into_element()
}

/// The connection switch (`tailscaleConnection`).
fn connection(vpn: &Vpn, editable: bool, actions: &Rc<dyn Actions>) -> Element {
    let toggle = Rc::clone(actions);
    let devices = tailscale::devices(&vpn.nodes);
    let online = devices.iter().filter(|node| node.online).count();
    let id = vpn.id.clone();
    let connected = vpn.connected;
    control_row(if connected {
        "Connected".to_owned()
    } else if vpn.subtitle.is_empty() {
        "Unavailable".to_owned()
    } else {
        vpn.subtitle.clone()
    })
    .subtitle(format!(
        "{online} of {} tailnet devices online",
        devices.len()
    ))
    .icon("network-vpn-symbolic")
    .passive()
    .selected(connected)
    .toggle(connected, move |_: bool| toggle.vpn(&id, !connected))
    .toggle_enabled(editable)
    .into_element()
}

/// The exit node in use, and the way to stop using it (`tailscaleCurrentExit`).
fn current_exit(vpn: &Vpn, editable: bool, actions: &Rc<dyn Actions>) -> Element {
    let chosen = &vpn.exit_node;
    let active = vpn.nodes.iter().find(|node| &node.id == chosen);
    let title = if chosen.is_empty() {
        "Direct connection".to_owned()
    } else if let Some(node) = active {
        tailscale::exit_label(node)
    } else {
        "Exit node unavailable".to_owned()
    };
    let subtitle = if !vpn.connected {
        "Tailscale is disconnected"
    } else if !chosen.is_empty() {
        if active.is_some_and(|node| node.online) {
            "Current exit node"
        } else {
            "Exit node is offline"
        }
    } else {
        "Choose a location to use an exit node"
    };
    let stop = Rc::clone(actions);
    let mut row = control_row(title)
        .subtitle(subtitle)
        .icon("network-workgroup-symbolic")
        .passive()
        .height(48.0)
        .enabled(editable);
    if !chosen.is_empty() {
        row = row.action("Stop using", move |()| {
            stop.tailscale_edit(&|state| {
                state.pending = Some(Pending {
                    id: String::new(),
                    label: "Normal connection".to_owned(),
                });
            });
        });
    }
    row.into_element()
}

/// The search field above the table (`FilterField`): its text is the page's query, which the page also clears (Escape, a change
/// of tab), so the field takes the query again whenever it differs.
#[derive(PartialEq)]
struct Query {
    query: String,
    placeholder: &'static str,
    on_change: EventHandler<String>,
}

impl Component for Query {
    fn render(&self) -> impl IntoElement {
        let mut value = use_state(|| self.query.clone());
        use_side_effect_with_deps(&self.query, move |query: &String| {
            value.set_if_modified(query.clone());
        });
        search_field(value, self.on_change.clone())
            .placeholder(self.placeholder)
            .fill_width()
            .well()
    }
}

fn search(state: &State, actions: &Rc<dyn Actions>) -> Element {
    let edit = Rc::clone(actions);
    Query {
        query: state.query.clone(),
        placeholder: if state.tab == Tab::Exit {
            "Search location or server"
        } else {
            "Search name or address"
        },
        on_change: EventHandler::new(move |text: String| {
            edit.tailscale_edit(&|state| {
                state.query.clone_from(&text);
                state.current = 0;
                state.navigating = false;
            });
        }),
    }
    .into_element()
}

/// All, My devices and VPN locations: which exit nodes to list.
fn sources(state: &State, actions: &Rc<dyn Actions>) -> Element {
    let select = Rc::clone(actions);
    segment_rail(
        Source::ALL
            .iter()
            .map(|source| (source.key().to_owned(), source.title().to_owned()))
            .collect(),
        state.source.key(),
        move |key: String| {
            if let Some(source) = Source::parse(&key) {
                select.tailscale_edit(&|state| {
                    state.source = source;
                    state.current = 0;
                });
            }
        },
    )
    .into_element()
}

/// The widths of the devices table's columns: the name takes what the other three leave.
fn column_widths() -> [f32; 4] {
    [(WIDTH - 210.0).max(136.0), 126.0, 84.0, 80.0]
}

/// The table: the header on the Devices tab, then the rows, scrolling when they are more than fit.
fn table(vpn: &Vpn, state: &State, editable: bool, actions: &Rc<dyn Actions>) -> Element {
    let exit = state.tab == Tab::Exit;
    let nodes = tailscale::filtered(vpn, state);
    let widths = column_widths();
    let mut rows = rect().width(Size::px(WIDTH));
    for (index, node) in nodes.iter().enumerate() {
        rows = rows.child(node_row(vpn, state, node, index, editable, actions));
    }
    let header = (!exit).then(|| {
        let sort = Rc::clone(actions);
        table_header(
            tailscale::COLUMNS
                .iter()
                .zip(widths)
                .map(|(key, width)| TableColumn::new(*key, width))
                .collect(),
            state.sort.clone(),
            state.descending,
            move |key: String| {
                sort.tailscale_edit(&|state| {
                    state.descending =
                        state.sort.as_deref() == Some(key.as_str()) && !state.descending;
                    state.sort = Some(key.clone());
                    state.current = 0;
                });
            },
        )
    });
    let empty = nodes.is_empty().then(|| {
        let tokens = bingux_ui::surface::tokens_now();
        let text = if !state.query.is_empty() {
            "No matches. Try a different search."
        } else if exit {
            "No exit nodes available"
        } else {
            "No tailnet devices available"
        };
        rect()
            .width(Size::px(WIDTH))
            .height(Size::flex(1.0))
            .main_align(Alignment::Center)
            .cross_align(Alignment::Center)
            .child(
                DESK_CAPTION
                    .paragraph(&tokens, text)
                    .width(Size::fill())
                    .text_align(TextAlign::Center),
            )
    });
    rect()
        .width(Size::fill())
        .height(Size::flex(1.0))
        .content(Content::Flex)
        .spacing(0.0)
        .maybe_child(header)
        .child(
            rect().width(Size::fill()).height(Size::flex(1.0)).child(
                ScrollView::new()
                    .width(Size::fill())
                    .height(Size::fill())
                    .child(rows),
            ),
        )
        .maybe_child(empty)
        .into_element()
}

/// One node's row.
fn node_row(
    vpn: &Vpn,
    state: &State,
    node: &Node,
    index: usize,
    editable: bool,
    actions: &Rc<dyn Actions>,
) -> Element {
    let exit = state.tab == Tab::Exit;
    let active = exit && node.id == vpn.exit_node;
    let enabled = !exit || (editable && node.online);
    let chosen = state
        .pending
        .as_ref()
        .is_some_and(|pending| pending.id == node.id);
    let content = if exit {
        exit_cells(state, node, active, enabled)
    } else {
        device_cells(state, node, active)
    };
    let press = Rc::clone(actions);
    let (id, label) = (node.id.clone(), tailscale::exit_label(node));
    let menu = Rc::clone(actions);
    let copy_id = node.id.clone();
    let has_address = !node.ips.is_empty();
    let mut copy = menu_item("Copy IP address", move |()| {
        menu.tailscale_copy(&copy_id);
    });
    if !has_address {
        copy = copy.disabled();
    }
    let items = vec![copy];
    table_row(content, WIDTH, if exit { EXIT_ROW } else { DEVICE_ROW })
        .selected(active || chosen)
        .current(state.navigating && state.current == index)
        .enabled(enabled)
        .label(format!(
            "{}, {}, {}",
            tailscale::title(node),
            if node.online { "Online" } else { "Offline" },
            if exit {
                "choose exit node"
            } else {
                "right-click for options"
            }
        ))
        .menu(items)
        .on_press(move |()| {
            press.tailscale_edit(&|state| {
                state.current = index;
                state.navigating = false;
                if exit && !active && enabled {
                    state.pending = Some(Pending {
                        id: id.clone(),
                        label: label.clone(),
                    });
                }
            });
        })
        .into_element()
}

fn desk_text(ink: DeskPaint) -> TextStyle {
    TextStyle {
        ink: Ink::Desk(ink),
        ..DESK_CAPTION
    }
}

/// The four cells of a device row: the name with its icon, the address, the state and the system.
fn device_cells(state: &State, node: &Node, active: bool) -> Element {
    let widths = column_widths();
    let tokens = bingux_ui::surface::tokens_now();
    let icon = if ["android", "iOS"].contains(&node.os.as_str()) {
        "phone-symbolic"
    } else {
        "computer-symbolic"
    };
    let name = rect()
        .width(Size::px(widths[0]))
        .height(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .child(
            rect()
                .width(Size::px(30.0))
                .padding((0.0, 0.0, 0.0, 6.0))
                .child(
                    symbolic_icon(icon)
                        .size(IconSize::Row)
                        .paint(Paint::Desk(DeskPaint::Muted)),
                ),
        )
        .child(table_cell(
            tailscale::title(node),
            widths[0] - 30.0,
            DeskPaint::Text,
        ));
    let copied = state.copied.as_deref() == Some(node.id.as_str());
    let address = if copied {
        "Copied".to_owned()
    } else {
        node.ips
            .first()
            .cloned()
            .unwrap_or_else(|| "\u{2014}".to_owned())
    };
    let tone = if node.online {
        DeskPaint::Success
    } else {
        DeskPaint::Muted
    };
    let dot = rect()
        .width(Size::px(6.0))
        .height(Size::px(6.0))
        .corner_radius(CornerRadius::new_all(3.0))
        .tw(&tokens, &[bg(Paint::Desk(tone))]);
    let status = rect()
        .width(Size::px(widths[2]))
        .height(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .child(rect().padding((0.0, 0.0, 0.0, 6.0)).child(dot))
        .child(table_cell(
            if active {
                "In use"
            } else if node.is_self {
                "This PC"
            } else if node.online {
                "Online"
            } else {
                "Offline"
            },
            widths[2] - 12.0,
            tone,
        ));
    rect()
        .width(Size::px(WIDTH))
        .height(Size::fill())
        .horizontal()
        .child(name)
        .child(table_cell(
            address,
            widths[1],
            if copied {
                DeskPaint::Success
            } else {
                DeskPaint::Text
            },
        ))
        .child(status)
        .child(table_cell(
            if node.os.is_empty() {
                "\u{2014}".to_owned()
            } else {
                node.os.clone()
            },
            widths[3],
            DeskPaint::Muted,
        ))
        .into_element()
}

/// An exit node's row: its flag, its place and where it comes from, "Connected" when in use and the radio of the choice.
fn exit_cells(state: &State, node: &Node, active: bool, enabled: bool) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    let flag = tailscale::flag(node);
    let glyph: Element = if flag.is_empty() {
        symbolic_icon("computer-symbolic")
            .size(IconSize::Row)
            .paint(Paint::Desk(DeskPaint::Muted))
            .into_element()
    } else {
        label()
            .text(flag)
            .font_family("Noto Color Emoji")
            .font_size(22.0)
            .into_element()
    };
    let place = !(node.city.is_empty() && node.country.is_empty());
    let mut parts: Vec<String> = Vec::new();
    if !node.provider.is_empty() {
        parts.push(node.provider.clone());
    }
    if place {
        parts.push(tailscale::title(node));
    }
    if !node.online {
        parts.push("Offline".to_owned());
    }
    let subtitle = if parts.is_empty() {
        "Your device".to_owned()
    } else {
        parts.join(" \u{b7} ")
    };
    let title = TextStyle {
        ink: Ink::Desk(if enabled {
            DeskPaint::Text
        } else {
            DeskPaint::Muted
        }),
        weight: FontWeight::MEDIUM,
        ..DESK_TEXT
    };
    let chosen = match &state.pending {
        Some(pending) => pending.id == node.id,
        None => active,
    };
    let radio = rect()
        .width(Size::px(16.0))
        .height(Size::px(16.0))
        .corner_radius(CornerRadius::new_all(8.0))
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .tw(
            &tokens,
            &[border(Line::Edge(if chosen {
                Paint::Accent
            } else {
                Paint::Desk(DeskPaint::Outline)
            }))],
        )
        .maybe_child(chosen.then(|| {
            rect()
                .width(Size::px(8.0))
                .height(Size::px(8.0))
                .corner_radius(CornerRadius::new_all(4.0))
                .tw(&tokens, &[bg(Paint::Accent)])
        }));
    rect()
        .width(Size::px(WIDTH))
        .height(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .padding((0.0, 14.0, 0.0, 8.0))
        .spacing(10.0)
        .child(
            rect()
                .width(Size::px(28.0))
                .height(Size::px(28.0))
                .main_align(Alignment::Center)
                .cross_align(Alignment::Center)
                .child(glyph),
        )
        .child(
            rect()
                .width(Size::flex(1.0))
                .spacing(2.0)
                .child(
                    title
                        .label(&tokens, tailscale::exit_label(node))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .child(
                    DESK_CAPTION
                        .label(&tokens, subtitle)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
        )
        .maybe_child(
            active.then(|| DESK_CAPTION.label_in_paint(&tokens, "Connected", Paint::Accent)),
        )
        .child(radio)
        .into_element()
}

/// The choice under the exit nodes: what is chosen, Cancel and Connect (`tailscaleApplyExit`).
fn footer(
    vpn: &Vpn,
    state: &State,
    data: &Data,
    editable: bool,
    actions: &Rc<dyn Actions>,
) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    let text = if data.busy {
        "Connecting\u{2026}".to_owned()
    } else if let Some(pending) = &state.pending {
        if pending.id.is_empty() {
            "Direct connection".to_owned()
        } else {
            pending.label.clone()
        }
    } else {
        "Select a location".to_owned()
    };
    let ink = if state.pending.is_some() {
        DeskPaint::Text
    } else {
        DeskPaint::Muted
    };
    let (cancel, apply) = (Rc::clone(actions), Rc::clone(actions));
    rect()
        .width(Size::fill())
        .height(Size::px(40.0))
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(8.0)
        .child(
            rect().width(Size::flex(1.0)).child(
                desk_text(ink)
                    .label(&tokens, text)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            ),
        )
        .maybe_child(state.pending.is_some().then(|| {
            desk_button("Cancel", move |()| {
                cancel.tailscale_edit(&|state| state.pending = None);
            })
        }))
        .child(
            desk_button(
                if state
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.id.is_empty())
                {
                    "Disconnect"
                } else {
                    "Connect"
                },
                move |()| apply.tailscale_apply(),
            )
            .enabled(tailscale::can_apply(vpn, state, editable)),
        )
        .into_element()
}

/// The four flags, each a row with a switch (`tailscaleSetting_*`), and the message when the preferences could not be read.
fn settings(vpn: &Vpn, editable: bool, actions: &Rc<dyn Actions>) -> Element {
    let mut list = rect().width(Size::px(WIDTH - 8.0)).spacing(8.0);
    for (flag, title, description, icon) in tailscale::SETTINGS {
        let toggle = Rc::clone(actions);
        let known = tailscale::preference(&vpn.preferences, flag);
        let on = known == Some(true);
        list = list.child(
            control_row(title)
                .subtitle(description)
                .icon(icon)
                .passive()
                .toggle(on, move |_: bool| toggle.tailscale_flag(flag, !on))
                .toggle_enabled(editable && known.is_some()),
        );
    }
    if vpn.preferences.is_empty() {
        list = list.child(
            state_message("Could not read Tailscale preferences")
                .detail("Check that your account may change Tailscale settings.")
                .compact()
                .tone(Tone::Danger),
        );
    }
    rect()
        .width(Size::fill())
        .height(Size::flex(1.0))
        .child(
            ScrollView::new()
                .width(Size::fill())
                .height(Size::fill())
                .child(list),
        )
        .into_element()
}
