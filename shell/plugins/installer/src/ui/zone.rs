//! The time zone page (`InstallerTimezonePage.qml`): a world map with a dot for each city, a search field and a list of cities, and
//! the clock switch. A click on the map picks the nearest city within a radius; hovering shows its name; the list picks the same
//! way and moves the marker.

use std::rc::Rc;

use bingux_ui::component::ComponentName;
use bingux_ui::desktop::{kiosk_field, kiosk_option, kiosk_switch_row, kiosk_text};
use bingux_ui::embed::view::*;
use bingux_ui::style::{DeskPaint, Paint};
use bingux_ui::surface::use_tokens;

use super::{Bus, Cx, GAP};
use crate::timezones::{self, MAP_ASPECT, MAP_SVG};
use crate::wizard::Msg;

/// What the page needs of the wizard.
#[derive(PartialEq)]
struct ZonePage {
    timezone: String,
    query: String,
    ntp: bool,
    ui: f32,
    bus: Bus,
    /// The page's size before it has measured itself: what the card gives a page with a one-line header.
    estimate: (f32, f32),
}

pub fn timezone(cx: &Cx) -> Element {
    let ui = cx.ui;
    // A title of 26 px at line height 1.05, 14 px of gap and a one-line lead of 17 px at 1.25.
    let header =
        (26.0 * ui).round() * 1.05 + (14.0 * ui).round() + ((17.0 * ui).round() * 1.25).ceil();
    ZonePage {
        timezone: cx.w.state.timezone.clone(),
        query: cx.w.zone_query.clone(),
        ntp: cx.w.state.ntp,
        ui,
        bus: cx.bus.clone(),
        estimate: cx.metrics.body(true, header.ceil()),
    }
    .into_element()
}

fn scaled(px: f32, ui: f32) -> f32 {
    (px * ui).round()
}

impl Component for ZonePage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        let mut hovered = use_state(|| None::<usize>);
        let mut callout = use_state(|| (0.0_f32, 0.0_f32));
        let (mut width, mut height) = size();
        if width < 1.0 || height < 1.0 {
            (width, height) = self.estimate;
        }
        let list_width = scaled(300.0, ui);
        let column_gap = scaled(20.0, ui);
        let label_height = scaled(30.0, ui) + scaled(18.0, ui);
        let map_width = (width - list_width - column_gap)
            .min((height - label_height) * MAP_ASPECT)
            .floor()
            .max(0.0);
        let map_height = map_width / MAP_ASPECT;
        let snap = scaled(56.0, ui);
        let zones = timezones::zones();
        let chosen = zones.iter().position(|zone| zone.zone == self.timezone);

        // The map and the line under it.
        let press_bus = self.bus.clone();
        let dots = zones.iter().map(|zone| {
            let (x, y) = zone.at(map_width, map_height);
            let dot = scaled(5.0, ui);
            rect()
                .position(
                    Position::new_absolute()
                        .top(y - dot / 2.0)
                        .left(x - dot / 2.0),
                )
                .width(Size::px(dot))
                .height(Size::px(dot))
                .corner_radius(dot / 2.0)
                .background(Color::WHITE.with_a(140))
                .into_element()
        });
        let ring = hovered().map(|index| {
            let (x, y) = zones[index].at(map_width, map_height);
            let edge = scaled(26.0, ui);
            rect()
                .position(
                    Position::new_absolute()
                        .top(y - edge / 2.0)
                        .left(x - edge / 2.0),
                )
                .width(Size::px(edge))
                .height(Size::px(edge))
                .corner_radius(edge / 2.0)
                .border(
                    Border::new()
                        .width(2.0)
                        .alignment(BorderAlignment::Inner)
                        .fill(Color::WHITE),
                )
        });
        let marker = chosen.map(|index| {
            let (x, y) = zones[index].at(map_width, map_height);
            let edge = scaled(18.0, ui);
            rect()
                .position(
                    Position::new_absolute()
                        .top(y - edge / 2.0)
                        .left(x - edge / 2.0),
                )
                .width(Size::px(edge))
                .height(Size::px(edge))
                .corner_radius(edge / 2.0)
                .background(Paint::Accent.color(&tokens))
                .border(
                    Border::new()
                        .width(3.0)
                        .alignment(BorderAlignment::Inner)
                        .fill(Color::WHITE),
                )
        });
        let target = hovered().or(chosen);
        let callout_box = target.map(|index| {
            let zone = &zones[index];
            let (point_x, point_y) = zone.at(map_width, map_height);
            let (w, h) = callout();
            let x = (point_x - w / 2.0).clamp(4.0, (map_width - w - 4.0).max(4.0));
            let y = if point_y - h - 16.0 >= 4.0 {
                point_y - h - 16.0
            } else {
                point_y + 16.0
            };
            rect()
                .position(Position::new_absolute().top(y).left(x))
                .corner_radius(8.0)
                .background(DeskPaint::Elevated.color(&tokens))
                .border(
                    Border::new()
                        .width(1.0)
                        .alignment(BorderAlignment::Inner)
                        .fill(Paint::Accent.color(&tokens)),
                )
                .padding(Gaps::new(
                    scaled(6.0, ui),
                    scaled(11.0, ui),
                    scaled(6.0, ui),
                    scaled(11.0, ui),
                ))
                .on_sized(move |event: Event<SizedEventData>| {
                    callout.set_if_modified((event.area.width(), event.area.height()));
                })
                .child(
                    kiosk_text(zone.city(), ui)
                        .size(17.0)
                        .semibold()
                        .fit()
                        .single_line()
                        .tone(bingux_ui::desktop::KioskTone::Text),
                )
                .child(kiosk_text(zone.spoken(), ui).size(14.0).fit().single_line())
        });
        let map = rect()
            .width(Size::px(map_width))
            .height(Size::px(map_height))
            .overflow(Overflow::Clip)
            .cursor(CursorIcon::Pointer)
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(map_width))
                    .height(Size::px(map_height))
                    .corner_radius(12.0)
                    .background(Color::BLACK.with_a(77)),
            )
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .opacity(0.8)
                    .child(
                        SvgViewer::new(ImageSource::from((MAP_SVG.as_ptr() as usize, MAP_SVG)))
                            .width(Size::px(map_width))
                            .height(Size::px(map_height))
                            // 62 KB of paths: rasterised on a worker, so the page's first turn does not wait for it.
                            .async_rasterization(true)
                            .show_loader(false),
                    ),
            )
            .children(dots)
            .maybe_child(ring)
            .maybe_child(marker)
            .maybe_child(callout_box)
            .on_pointer_move(move |event: Event<PointerEventData>| {
                let at = event.element_location();
                hovered.set_if_modified(timezones::nearest(
                    at.x as f32,
                    at.y as f32,
                    map_width,
                    map_height,
                    snap,
                ));
            })
            .on_pointer_leave(move |_| hovered.set_if_modified(None))
            .on_press(move |event: Event<PressEventData>| {
                let PressEventData::Mouse(mouse) = &*event else {
                    return;
                };
                let at = mouse.element_location;
                if let Some(index) =
                    timezones::nearest(at.x as f32, at.y as f32, map_width, map_height, snap)
                {
                    press_bus.push(Msg::Zone(timezones::zones()[index].zone.clone()));
                }
            });
        let label = rect()
            .width(Size::px(map_width))
            .height(Size::px(label_height))
            .padding(Gaps::new(scaled(18.0, ui), 0.0, 0.0, 0.0))
            .child(
                kiosk_text(
                    format!("Time zone: {}", self.timezone.replace('_', " ")),
                    ui,
                )
                .size(24.0)
                .single_line()
                .tone(bingux_ui::desktop::KioskTone::Text),
            );
        let map_column = rect().width(Size::px(map_width)).child(map).child(label);

        // The search, the list of whole rows, and the clock switch at the bottom.
        let pitch = scaled(58.0, ui) + 4.0;
        let search_height = scaled(46.0, ui);
        let clock_height = 30.0 + 2.0 + (scaled(15.0, ui) * 1.21).ceil();
        let switch_gap = scaled(16.0, ui);
        let room = height - search_height - GAP - clock_height - switch_gap;
        let rows = ((room + 4.0) / pitch).floor().max(0.0);
        let list_height = (rows * pitch - 4.0).max(0.0);
        let matches = Rc::new(timezones::matches(&self.query));
        let chosen_zone = self.timezone.clone();
        let list_bus = self.bus.clone();
        let list = VirtualScrollView::new_with_data(
            (Rc::clone(&matches), chosen_zone, list_bus, ui),
            move |item, (matches, chosen, bus, ui): &(Rc<Vec<usize>>, String, Bus, f32)| {
                let Some(&index) = matches.get(item.index) else {
                    return rect().key(item.index).into();
                };
                let zone = &timezones::zones()[index];
                let selected = zone.zone == *chosen;
                let bus = bus.clone();
                let name = zone.zone.clone();
                rect()
                    .key(item.index)
                    .width(Size::fill())
                    .height(Size::px(pitch))
                    .padding(Gaps::new(0.0, 0.0, 4.0, 0.0))
                    .child(
                        kiosk_option(zone.city(), *ui, move |()| {
                            bus.push(Msg::Zone(name.clone()))
                        })
                        .detail(zone.spoken())
                        .selected(selected)
                        .ticked(selected),
                    )
                    .into()
            },
        )
        .length(matches.len())
        .item_size(pitch)
        .show_scrollbar(false)
        .width(Size::fill())
        .height(Size::px(list_height));
        let list_column = rect()
            .position(Position::new_absolute().top(0.0).left(width - list_width))
            .width(Size::px(list_width))
            .height(Size::px(height))
            .child(
                kiosk_field(self.query.clone(), ui, {
                    let bus = self.bus.clone();
                    move |text: String| bus.push(Msg::ZoneQuery(text))
                })
                .placeholder("Search cities or regions"),
            )
            .child(rect().height(Size::px(GAP)))
            .child(list)
            .child(
                rect()
                    .position(Position::new_absolute().bottom(0.0).left(0.0))
                    .width(Size::px(list_width))
                    .child(
                        kiosk_switch_row("Set the clock automatically", self.ntp, ui, {
                            let bus = self.bus.clone();
                            move |on: bool| bus.push(Msg::Ntp(on))
                        })
                        .note("Uses systemd-timesyncd."),
                    ),
            );
        rect()
            .component("TimezonePage")
            .width(Size::fill())
            .height(Size::fill())
            .on_sized(move |event: Event<SizedEventData>| {
                size.set_if_modified((event.area.width(), event.area.height()));
            })
            .child(map_column)
            .child(list_column)
    }
}
