//! The bar's root: search on the left, the clock in the middle, and the right zone, over the bar's glass with its divider
//! (`shell.qml:1116-1360`).
//!
//! The controls are bingux-ui pills. What each one shows comes from the [`Model`](crate::model::Model); what it asks for goes
//! out through [`Actions`](super::Actions).

use std::rc::Rc;

use bingux_ui::desktop::{
    AnchorRect, MetricReadout, MetricScale, TRAY_WHEEL, activity_indicator, metric_readouts,
    notification_badge, pill, status_indicator, symbolic_icon,
};
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::space;
use bingux_ui::style::{
    Align, DeskPaint, Dim, IconSize, Paint, S0, S2, Space, Tw, bg, center, flex_col, flex_row, gap,
    h, items, p,
};
use bingux_ui::surface::{provide_enabled, tokens_now};

use super::widths;
use super::{Actions, Ctx, Slot, TrayClick};
use crate::config::{Config, Context, Widget};
use crate::layout::{self, Control};
use crate::model::{Capture, Clock, Indicators, Keyboard, Model, Panel, Privacy, TrayItem};
use bingux_statusd_client::metrics::Metrics;
use bingux_statusd_client::monitor::Monitor;
use bingux_statusd_client::readout;

/// How a sidebar beside the bar changes its divider (`shell.qml:1104-1113`): the divider stops short of the side that faces the
/// sidebar by the size of the corner join, and a sidebar along the top covers it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Join {
    /// The corner join's size at the left end, 0 when nothing is beside that side.
    pub left: f32,
    /// The same at the right end.
    pub right: f32,
    /// The divider is hidden: a sidebar lies under the bar.
    pub covered: bool,
}

/// The bar.
#[derive(Clone, PartialEq)]
pub struct Bar {
    pub ctx: Ctx,
    /// The surface's width in logical pixels.
    pub width: f32,
    /// What a sidebar beside it does to its divider.
    pub join: Join,
}

fn primary() -> Space {
    space::BAR_PRIMARY_PAD
}

/// A callback that tells the plugin where `slot` is.
fn area(actions: &Rc<dyn Actions>, slot: Slot) -> impl Fn(AnchorRect) + 'static {
    let actions = Rc::clone(actions);
    move |rect: AnchorRect| actions.area(slot.clone(), rect)
}

/// A callback for the pointer coming to and leaving `slot`.
fn hover(actions: &Rc<dyn Actions>, slot: Slot) -> impl Fn(Option<AnchorRect>) + 'static {
    let actions = Rc::clone(actions);
    move |at: Option<AnchorRect>| actions.hover(slot.clone(), at.is_some())
}

fn icon(name: &str) -> bingux_ui::embed::view::Element {
    symbolic_icon(name).size(IconSize::Control).into_element()
}

/// A control of the bar as the context has it: live where the context allows `widget`, otherwise drawn dimmed to 0.4 and taking
/// no pointer and no key (`StatusBar.qml`: `enabled: root.allowed(...)`, `opacity: enabled ? 1 : 0.4`).
fn live(
    ctx: &Ctx,
    widget: Widget,
    control: bingux_ui::embed::view::Element,
) -> bingux_ui::embed::view::Element {
    if ctx.config().context.allows(widget) {
        control
    } else {
        Inert { control }.into_element()
    }
}

/// A control that is shown and cannot be used.
#[derive(PartialEq)]
struct Inert {
    control: bingux_ui::embed::view::Element,
}

impl Component for Inert {
    fn render(&self) -> impl IntoElement {
        provide_enabled(false);
        rect().opacity(0.4).child(self.control.clone())
    }
}

/// The search button: a 16 px glyph in a 48 px control (`BarSearchButton.qml`).
/// What a widget with a custom presentation shows in place of its native look (`WidgetFace.qml`): the icon, then the text, 8 px
/// apart, the text 220 px wide at most.
fn face_view(
    face: &layout::Face,
    default_label: &str,
    default_icon: &str,
) -> bingux_ui::embed::view::Element {
    let tokens = tokens_now();
    let mut row = rect().tw(&tokens, &[flex_row(), items(Align::Center), gap(S2)]);
    if face.show_icon {
        row = row.child(icon(face.icon.as_deref().unwrap_or(default_icon)));
    }
    if face.show_text {
        let text = face.label.as_deref().unwrap_or(default_label).to_owned();
        row = row.child(
            rect().max_width(Size::px(220.0)).child(
                bingux_ui::style::DESK_TEXT
                    .label(&tokens, text)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            ),
        );
    }
    row.into_element()
}

/// How wide [`face_view`] is (`WidgetFace.implicitWidth`).
fn face_width(face: &layout::Face, default_label: &str) -> f64 {
    let icon = if face.show_icon { 16.0 } else { 0.0 };
    let text = if face.show_text {
        f64::from(bingux_ui::controls::text_width(
            face.label.as_deref().unwrap_or(default_label),
            bingux_ui::style::DESK_TEXT,
        ))
        .min(220.0)
    } else {
        0.0
    };
    let gap = if face.show_icon && face.show_text {
        8.0
    } else {
        0.0
    };
    icon + gap + text
}

fn search(ctx: &Ctx, face: Option<&layout::Face>) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    let content = match face {
        Some(face) => face_view(face, "Search", "system-search-symbolic"),
        None => icon("system-search-symbolic"),
    };
    live(
        ctx,
        Widget::Search,
        pill([content])
            .horizontal_padding(primary())
            .on_area(area(&actions, Slot::Search))
            .on_press("Search", move |()| press.toggle_search())
            .into_element(),
    )
}

/// The clock: the date and the time, each with digits that roll (`shell.qml:1150-1190`).
fn clock(
    ctx: &Ctx,
    clock: &Clock,
    selected: bool,
    face: Option<&layout::Face>,
) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    let style = widths::bar_style();
    let content = match face {
        Some(face) => vec![face_view(
            face,
            &format!("{} {}", clock.date, clock.time),
            "x-office-calendar-symbolic",
        )],
        None => vec![
            bingux_ui::desktop::rolling_text(&clock.date, style),
            bingux_ui::desktop::rolling_text(&clock.time, style),
        ],
    };
    pill(content)
        .horizontal_padding(primary())
        .selected(selected)
        .on_area(area(&actions, Slot::Clock))
        .on_press(
            format!("Calendar, {} {}", clock.date, clock.time),
            move |()| press.press(Slot::Clock),
        )
        .into_element()
}

/// The metrics pill: two readouts to a column (`SystemMetrics.qml`).
fn metrics_pill(
    ctx: &Ctx,
    metrics: &Metrics,
    monitors: &[Monitor],
    selected: bool,
    face: Option<&layout::Face>,
) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let (press, secondary) = (Rc::clone(&actions), Rc::clone(&actions));
    let readouts: Vec<MetricReadout> = monitors
        .iter()
        .map(|monitor| metric_readout(readout::readout_of(*monitor, metrics)))
        .collect();
    let content = match face {
        Some(face) => face_view(face, "System monitors", "computer-symbolic"),
        None => metric_readouts(&readouts),
    };
    pill([content])
        .horizontal_padding(primary())
        .selected(selected)
        .item_gap(space::PAD)
        .on_area(area(&actions, Slot::Metrics))
        .on_hover(hover(&actions, Slot::Metrics))
        .on_secondary(move |()| secondary.metrics_page(true))
        .on_press("System monitors", move |()| press.metrics_page(false))
        .into_element()
}

/// What the readout of the feed's reading is drawn from.
fn metric_readout(readout: readout::Readout) -> MetricReadout {
    MetricReadout {
        caption: readout.caption.to_owned(),
        value: readout.value,
        reserved: readout.reserved.to_owned(),
        number: readout.number,
        points: Rc::new(readout.points),
        end: readout.end,
        graph: readout.graph,
        scale: match readout.scale {
            readout::Scale::Fixed(top) => MetricScale::Fixed(top),
            readout::Scale::AtLeast(floor) => MetricScale::AtLeast(floor),
            readout::Scale::Rate => MetricScale::Rate,
        },
        accent: readout.accent,
    }
}

/// The keyboard layout selector: the short name of the layout in use (`InputSourceSelector.qml`).
fn keyboard_pill(
    ctx: &Ctx,
    keyboard: &Keyboard,
    selected: bool,
) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    let label = keyboard
        .current
        .and_then(|index| keyboard.sources.get(index))
        .map_or_else(
            || "--".to_owned(),
            |source| {
                if source.short_name.is_empty() {
                    source.id.clone()
                } else {
                    source.short_name.clone()
                }
            },
        );
    let tokens = tokens_now();
    let label_w = widths::keyboard_label(keyboard);
    let text = rect()
        .width(bingux_ui::embed::view::Size::px(label_w))
        .tw(&tokens, &[center()])
        .child(widths::bar_style().label(&tokens, label));
    let name = keyboard
        .current
        .and_then(|index| keyboard.sources.get(index))
        .map_or_else(
            || "Keyboard layout unavailable".to_owned(),
            |source| format!("Keyboard layout {}", source.display_name),
        );
    pill([text.into_element()])
        .horizontal_padding(primary())
        .selected(selected)
        .on_area(area(&actions, Slot::Keyboard))
        .on_hover(hover(&actions, Slot::Keyboard))
        .on_press(name, move |()| press.press(Slot::Keyboard))
        .into_element()
}

/// The indicator cluster that opens Control Centre (`SystemIndicators.qml`).
fn controls_pill(
    ctx: &Ctx,
    indicators: &Indicators,
    selected: bool,
    face: Option<&layout::Face>,
) -> bingux_ui::embed::view::Element {
    let tokens = tokens_now();
    let actions = Rc::clone(ctx.actions());
    let (press, wheel) = (Rc::clone(&actions), Rc::clone(&actions));
    let slot = |icon: &str, label: &str, shown: bool, available: bool| {
        status_indicator(icon, label)
            .shown(shown)
            .available(available)
            .into_element()
    };
    let extra = |extra: &crate::model::Extra| slot(&extra.icon, &extra.label, extra.active, true);
    let battery_label = if indicators.battery.present {
        format!(
            "Battery {} percent",
            indicators.battery.percentage.round() as i64
        )
    } else {
        "Battery status unavailable".to_owned()
    };
    let bluetooth_label = match indicators.bluetooth {
        Some(0) | None => "Bluetooth on".to_owned(),
        Some(count) => format!("Bluetooth, {count} connected"),
    };
    let sound = rect()
        .on_wheel(move |event: Event<WheelEventData>| {
            event.stop_propagation();
            // `SystemIndicators.qml:291`: 0.05 for a wheel turned away from the person, whatever its distance.
            wheel.volume(if event.delta_y > 0.0 { 0.05 } else { -0.05 });
        })
        .child(slot(
            indicators.sound.icon(),
            "Audio",
            indicators.sound.shown(),
            true,
        ));
    let row = rect()
        .tw(&tokens, &[flex_row(), items(Align::Center)])
        .margin(bingux_ui::embed::view::Gaps::new(0.0, -4.0, 0.0, 0.0))
        .child(slot(
            indicators.link.icon(),
            indicators.link.label(),
            indicators.link.shown(),
            true,
        ))
        .child(sound)
        .child(slot(
            &indicators.battery.icon(),
            &battery_label,
            indicators.battery.present,
            true,
        ))
        .child(slot(
            "bluetooth-active-symbolic",
            &bluetooth_label,
            indicators.bluetooth.is_some(),
            true,
        ))
        .child(extra(&indicators.microphone))
        .child(extra(&indicators.vpn))
        .child(extra(&indicators.dnd))
        .child(extra(&indicators.night_light))
        .child(extra(&indicators.power))
        .child(extra(&indicators.awake));
    let content = match face {
        Some(face) => face_view(face, "Control centre", "preferences-system-symbolic"),
        None => row.into_element(),
    };
    pill([content])
        .horizontal_padding(primary())
        .selected(selected)
        .on_area(area(&actions, Slot::Controls))
        .on_hover(hover(&actions, Slot::Controls))
        .on_press("Control Centre", move |()| press.press(Slot::Controls))
        .into_element()
}

/// The bell, or the badge with the unread count in its place (`BarNotificationButton.qml`).
fn bell(
    ctx: &Ctx,
    count: i64,
    pulse: u64,
    selected: bool,
    custom: Option<&layout::Face>,
) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    let face = match custom {
        Some(custom) => face_view(
            custom,
            "Notifications",
            "preferences-system-notifications-symbolic",
        ),
        None if count > 0 => notification_badge(count).pulse(pulse).into_element(),
        None => icon("preferences-system-notifications-symbolic"),
    };
    live(
        ctx,
        Widget::Notifications,
        pill([face])
            .horizontal_padding(primary())
            .selected(selected)
            .on_area(area(&actions, Slot::Bell))
            .on_hover(hover(&actions, Slot::Bell))
            .on_press("Notifications", move |()| press.press(Slot::Bell))
            .into_element(),
    )
}

/// The More button, shown while something overflowed (`BarOverflowButton.qml`).
fn more(ctx: &Ctx, selected: bool) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    pill([icon("view-more-symbolic")])
        .horizontal_padding(primary())
        .selected(selected)
        .on_area(area(&actions, Slot::More))
        .on_hover(hover(&actions, Slot::More))
        .on_press("More status controls", move |()| press.press(Slot::More))
        .into_element()
}

/// The microphone and camera marks (`PrivacyIndicators.qml`).
fn privacy_row(ctx: &Ctx, privacy: &Privacy) -> bingux_ui::embed::view::Element {
    let tokens = tokens_now();
    let actions = Rc::clone(ctx.actions());
    let mut row = rect().tw(
        &tokens,
        &[flex_row(), items(Align::Center), gap(space::BAR_GAP)],
    );
    for (index, (shown, name, tip)) in [
        (privacy.camera, "camera-web-symbolic", "Camera in use"),
        (
            privacy.microphone,
            "audio-input-microphone-symbolic",
            "Microphone in use",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if shown {
            row = row.child(
                activity_indicator("")
                    .icon(name)
                    .tooltip(tip)
                    .on_hover(hover(&actions, Slot::Privacy(index))),
            );
        }
    }
    row.into_element()
}

/// The tray: 32 px an item (`Tray.qml`).
fn tray_row(
    ctx: &Ctx,
    items: &[TrayItem],
    open: &[Panel],
    face: Option<&layout::Face>,
) -> bingux_ui::embed::view::Element {
    let tokens = tokens_now();
    let mut row = rect().tw(&tokens, &[flex_row(), items_center()]);
    for (index, item) in items.iter().take(widths::TRAY_VISIBLE).enumerate() {
        row = row.child(tray_item(
            ctx,
            item,
            open.contains(&Panel::Tray(index)),
            face,
        ));
    }
    pill([row.into_element()])
        .horizontal_padding(S0)
        .into_element()
}

fn items_center() -> bingux_ui::style::Util {
    items(Align::Center)
}

/// The recording indicator (`RecordingIndicator.qml`).
fn capture_pill(ctx: &Ctx, capture: &Capture, label: &str) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    let finalizing = capture.state == "finalizing";
    let (colour, trailing) = if finalizing {
        (DeskPaint::SavingIndicator, "document-save-symbolic")
    } else if capture.recording() {
        (
            DeskPaint::RecordingIndicator,
            "media-playback-stop-symbolic",
        )
    } else {
        (DeskPaint::PrivacyIndicator, "media-playback-stop-symbolic")
    };
    let mut indicator = activity_indicator(label)
        .filled(true)
        .colour(colour)
        .trailing_icon(trailing)
        .on_hover(hover(&actions, Slot::Capture));
    if capture.state == "countdown" {
        indicator = indicator.icon("media-record-symbolic");
    }
    if !finalizing {
        let hovered = capture.hover.as_ref().map(|hover| hover.at_ms);
        indicator = indicator.on_press(move |()| press.stop_capture(hovered));
    }
    indicator.into_element()
}

impl Bar {
    /// One control of the right zone as the bar draws it; the More popup draws the same ones.
    pub(crate) fn control(
        ctx: &Ctx,
        control: Control,
        parts: &Parts,
    ) -> Option<bingux_ui::embed::view::Element> {
        Some(match control {
            Control::Capture => capture_pill(ctx, &parts.capture, &parts.capture_label),
            Control::Tray => tray_row(ctx, &parts.tray, &parts.open, parts.faces.get("tray")),
            Control::Privacy => privacy_row(ctx, &parts.privacy),
            Control::Metrics => metrics_pill(
                ctx,
                &parts.metrics,
                &parts.monitors,
                parts.open.contains(&Panel::Metrics),
                parts.faces.get("metrics"),
            ),
            Control::Keyboard => {
                keyboard_pill(ctx, &parts.keyboard, parts.open.contains(&Panel::Keyboard))
            }
            Control::Overflow => more(ctx, parts.open.contains(&Panel::Overflow)),
            Control::Workspaces => workspaces_button(ctx, parts),
            Control::Controls => controls_pill(
                ctx,
                &parts.indicators,
                parts.open.contains(&Panel::Controls),
                parts.faces.get("controls"),
            ),
            Control::Notifications => bell(
                ctx,
                parts.count,
                parts.pulse,
                parts.open.contains(&Panel::Notifications),
                parts.faces.get("notifications"),
            ),
        })
    }
}

/// What the bar read from the model in this render.
pub(crate) struct Parts {
    capture: Capture,
    capture_label: String,
    tray: Vec<TrayItem>,
    privacy: Privacy,
    metrics: Metrics,
    monitors: Vec<Monitor>,
    keyboard: Keyboard,
    indicators: Indicators,
    count: i64,
    pulse: u64,
    open: Vec<Panel>,
    faces: std::collections::BTreeMap<String, layout::Face>,
    workspaces: Vec<crate::model::WorkspaceRow>,
}

/// What the recording indicator says (`RecordingIndicator.label`).
fn capture_label(capture: &Capture) -> String {
    match capture.state.as_str() {
        "recording" => format!("{}  Stop", capture.elapsed),
        "finalizing" => "Saving\u{2026}".to_owned(),
        "countdown" => format!("Starting in {}", capture.countdown),
        "starting" => "Starting\u{2026}".to_owned(),
        _ => capture.elapsed.clone(),
    }
}

/// The room the right zone has: nothing moves into the More popup in a context that has no More button.
fn budget(context: Context, bar_width: f64, clock_width: f64) -> f64 {
    if context.allows(Widget::Overflow) {
        layout::controls_budget(bar_width, clock_width)
    } else {
        f64::INFINITY
    }
}

impl Parts {
    /// Reads every state the right zone shows (subscribes the calling root to them). What `context` leaves out is read as absent.
    pub(crate) fn read(model: &Model, context: Context) -> Self {
        Self::gather(model, context, true)
    }

    /// The same without subscribing: for a caller that is not a component (the plugin deciding what overflowed, a test).
    pub(crate) fn peek(model: &Model, context: Context) -> Self {
        Self::gather(model, context, false)
    }

    fn gather(model: &Model, context: Context, subscribe: bool) -> Self {
        macro_rules! take {
            ($state:expr) => {
                if subscribe {
                    $state.read().clone()
                } else {
                    $state.peek().clone()
                }
            };
        }
        let faces = take!(model.arrangement).faces;
        let (count, pulse) = take!(model.notifications);
        let capture = if context.allows(Widget::Capture) {
            take!(model.capture)
        } else {
            Capture::default()
        };
        Parts {
            capture_label: capture_label(&capture),
            capture,
            tray: if context.allows(Widget::Tray) {
                take!(model.tray)
            } else {
                Vec::new()
            },
            privacy: if context.allows(Widget::Privacy) {
                take!(model.privacy)
            } else {
                Privacy::default()
            },
            metrics: take!(model.metrics),
            monitors: take!(model.monitors),
            keyboard: take!(model.keyboard),
            indicators: take!(model.indicators),
            count,
            pulse,
            open: take!(model.open),
            faces,
            workspaces: take!(model.workspaces),
        }
    }

    /// The widths of the controls now, with the faces a person chose (`implicitWidth` of the QML items): a widget with a face is
    /// as wide as its face and its padding.
    pub(crate) fn sizes(&self, show_metrics: bool, clock: &Clock) -> Sizes {
        let mut widths = widths::right(
            &self.indicators,
            &self.keyboard,
            &self.tray,
            &self.privacy,
            &self.capture,
            &self.capture_label,
            self.count,
            show_metrics.then_some(self.monitors.as_slice()),
        );
        let padded = |name: &str, label: &str| -> Option<f64> {
            self.faces
                .get(name)
                .map(|face| face_width(face, label) + 2.0 * f64::from(widths::PRIMARY_PAD))
        };
        if let (Some(width), Some(faced)) =
            (&mut widths.metrics, padded("metrics", "System monitors"))
        {
            *width = faced;
        }
        if let Some(faced) = padded("controls", "Control centre") {
            widths.controls = faced;
        }
        if let Some(faced) = padded("notifications", "Notifications") {
            widths.notifications = faced;
        }
        if let (Some(width), Some(face)) = (&mut widths.tray, self.faces.get("tray")) {
            *width = self
                .tray
                .iter()
                .take(widths::TRAY_VISIBLE)
                .map(|item| face_width(face, &item.name) + 2.0 * f64::from(widths::PRIMARY_PAD))
                .sum();
        }
        widths.workspaces = Some(f64::from(self.workspaces_width()));
        let clock_text = format!("{} {}", clock.date, clock.time);
        Sizes {
            widths,
            clock: padded("clock", &clock_text).map_or_else(
                || widths::clock(&clock.date, &clock.time),
                |faced| faced as f32,
            ),
            search: padded("search", "Search")
                .map_or(layout::EDGE_WIDTH as f32, |faced| faced as f32),
        }
    }

    /// The workspace button: its face and 8 px at each side, at least 32 (`IconButton.qml:19`).
    fn workspaces_width(&self) -> f32 {
        let face = self.workspace_face();
        let label = crate::model::workspace_label(&self.workspaces);
        (face_width(&face, &label) + 16.0).max(32.0) as f32
    }

    fn workspace_face(&self) -> layout::Face {
        self.faces
            .get("workspaces")
            .cloned()
            .unwrap_or(layout::Face {
                show_icon: true,
                show_text: true,
                label: None,
                icon: None,
            })
    }
}

/// How wide each part of the bar is now.
pub(crate) struct Sizes {
    pub widths: layout::Widths,
    pub clock: f32,
    pub search: f32,
}

/// The width of an item of a zone now, `None` for a control that is not drawn.
fn item_width(item: &layout::Item, sizes: &Sizes) -> Option<f64> {
    use layout::Item;
    match item {
        Item::Control(control) => sizes.widths.of(*control),
        Item::Clock => Some(f64::from(sizes.clock)),
        Item::Search => Some(f64::from(sizes.search)),
        filler => Some(layout::filler_width(filler, |text| {
            f64::from(bingux_ui::controls::text_width(
                text,
                bingux_ui::style::DESK_TEXT,
            ))
        })),
    }
}

/// What moved into the More popup for a bar `width` px wide, with each one's width: in the native layout the tray and the metrics,
/// in another one what `overflowItems` moves (`shell.qml:952-985`), a control, the clock or a decoration.
pub fn overflowed(model: &Model, config: &Config, width: f32) -> Vec<(layout::Item, f32)> {
    use layout::Item;
    let parts = Parts::peek(model, config.context);
    let clock_state = model.clock.peek().clone();
    let sizes = parts.sizes(config.metrics, &clock_state);
    let arrangement = model.arrangement.peek().clone();
    if arrangement.native {
        return layout::plan(
            &sizes.widths,
            budget(config.context, f64::from(width), f64::from(sizes.clock)),
            &arrangement.right_controls(),
        )
        .overflow
        .into_iter()
        .map(|control| {
            (
                Item::Control(control),
                sizes.widths.of(control).unwrap_or(0.0) as f32,
            )
        })
        .collect();
    }
    let zones = [&arrangement.left, &arrangement.center, &arrangement.right];
    layout::overflow_custom(&arrangement, f64::from(width), &|item| {
        item_width(item, &sizes)
    })
    .into_iter()
    .map(|(zone, index)| {
        let item = zones[zone][index].clone();
        let each = item_width(&item, &sizes).unwrap_or(0.0) as f32;
        (item, each)
    })
    .collect()
}

/// The More popup's list: the overflowed controls in one column, 8 px apart (`shell.qml:633-694`).
#[derive(Clone, PartialEq)]
pub struct OverflowList {
    pub ctx: Ctx,
    pub width: f32,
}

impl Component for OverflowList {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let model = self.ctx.model();
        let parts = Parts::read(&model, self.ctx.config().context);
        let items = overflowed(&model, self.ctx.config(), self.width);
        let clock_state = model.clock.read().clone();
        let selected_clock = parts.open.contains(&Panel::Calendar);
        rect()
            .tw(&tokens, &[flex_col(), gap(space::BAR_GAP), p(S2)])
            .children(items.into_iter().filter_map(|(item, _)| {
                Bar::item(&self.ctx, &item, &parts, &clock_state, selected_clock)
            }))
    }
}

impl Component for Bar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let model = self.ctx.model();
        let clock_state = model.clock.read().clone();
        let parts = Parts::read(&model, self.ctx.config().context);
        let show_metrics = self.ctx.config().metrics;
        let sizes = parts.sizes(show_metrics, &clock_state);
        let clock_w = sizes.clock;
        let arrangement = model.arrangement.read().clone();
        if !arrangement.native {
            return self
                .custom(&arrangement, &parts, &sizes, &clock_state)
                .into_element();
        }
        let plan = layout::plan(
            &sizes.widths,
            budget(
                self.ctx.config().context,
                f64::from(self.width),
                f64::from(clock_w),
            ),
            &arrangement.right_controls(),
        );
        let right: Vec<bingux_ui::embed::view::Element> = plan
            .shown
            .iter()
            .filter_map(|control| Bar::control(&self.ctx, *control, &parts))
            .collect();
        let selected_clock = parts.open.contains(&Panel::Calendar);
        let left = rect()
            .position(
                bingux_ui::embed::view::Position::new_absolute()
                    .top(0.0)
                    .left(0.0),
            )
            .tw(&tokens, &[flex_row(), items(Align::Center), h(Dim::Box8)])
            .child(search(&self.ctx, parts.faces.get("search")));
        let middle = rect()
            .position(
                bingux_ui::embed::view::Position::new_absolute()
                    .top(0.0)
                    .left(0.0),
            )
            .width(bingux_ui::embed::view::Size::fill())
            .tw(&tokens, &[flex_row(), center(), h(Dim::Box8)])
            .child(clock(
                &self.ctx,
                &clock_state,
                selected_clock,
                parts.faces.get("clock"),
            ));
        let right = rect()
            .position(
                bingux_ui::embed::view::Position::new_absolute()
                    .top(0.0)
                    .right(0.0),
            )
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    gap(space::BAR_GAP),
                    h(Dim::Box8),
                ],
            )
            .children(right);
        let chrome = self.ctx.config().context.chrome();
        let divider = chrome.then(|| self.divider(&tokens));
        rect()
            .width(bingux_ui::embed::view::Size::fill())
            .height(bingux_ui::embed::view::Size::fill())
            .maybe(chrome, |bar| {
                bar.tw(&tokens, &[bg(Paint::Desk(DeskPaint::Bar))])
            })
            .maybe_child(divider)
            .child(super::menus::MenuHost {
                ctx: self.ctx.clone(),
            })
            .child(left)
            .child(middle)
            .child(right)
            .into_element()
    }
}

impl Bar {
    /// The 1 px line along the bar's bottom, stopping short of a sidebar's corner (`shell.qml:1104-1113`).
    fn divider(&self, tokens: &bingux_ui::theme::Tokens) -> bingux_ui::embed::view::Element {
        rect()
            .position(
                bingux_ui::embed::view::Position::new_absolute()
                    .bottom(0.0)
                    .left(0.0),
            )
            .width(bingux_ui::embed::view::Size::fill())
            .height(bingux_ui::embed::view::Size::px(1.0))
            .padding(bingux_ui::embed::view::Gaps::new(
                0.0,
                self.join.right,
                0.0,
                self.join.left,
            ))
            .maybe(!self.join.covered, |outer| {
                outer.child(
                    rect()
                        .width(bingux_ui::embed::view::Size::fill())
                        .height(bingux_ui::embed::view::Size::px(1.0))
                        .tw(tokens, &[bg(Paint::Desk(DeskPaint::BarDivider))]),
                )
            })
            .into_element()
    }

    /// A layout other than the native one: each zone is a row of its own (`leftControls`, `centerControls`, `rightControls`,
    /// `shell.qml:1078-1092`). The left row is at the left edge, the middle one centred and the right one at the right edge; a
    /// zone with a spring is as wide as `zoneBudget` says and its springs share what its other items leave.
    fn custom(
        &self,
        arrangement: &layout::Arrangement,
        parts: &Parts,
        sizes: &Sizes,
        clock_state: &Clock,
    ) -> bingux_ui::embed::view::Element {
        use layout::Item;
        let tokens = tokens_now();
        let width = f64::from(self.width);
        let hidden = layout::overflow_custom(arrangement, width, &|item| item_width(item, sizes));
        let more = !hidden.is_empty();
        let selected_clock = parts.open.contains(&Panel::Calendar);
        let drawn = |zone: usize, items: &[Item]| -> Vec<(Item, f64)> {
            items
                .iter()
                .enumerate()
                .filter(|(index, item)| match item {
                    Item::Control(Control::Overflow) => more,
                    _ => !hidden.contains(&(zone, *index)),
                })
                .filter_map(|(_, item)| Some((item.clone(), item_width(item, sizes)?)))
                .collect()
        };
        let (left, center, right) = (
            drawn(0, &arrangement.left),
            drawn(1, &arrangement.center),
            drawn(2, &arrangement.right),
        );
        let content = |items: &[(Item, f64)]| -> f64 {
            items
                .iter()
                .map(|(_, each)| each + layout::CONTROL_GAP)
                .sum()
        };
        let springs = |items: &[(Item, f64)]| items.iter().any(|(item, _)| *item == Item::Spring);
        let centre_budget = layout::zone_budget(content(&center), springs(&center), width, true);
        let side_budget = layout::zone_budget(content(&center), springs(&center), width, false);
        let zone = |items: Vec<(Item, f64)>, budget: f64, position: Option<Position>| {
            let has_spring = springs(&items);
            let children: Vec<bingux_ui::embed::view::Element> = items
                .iter()
                .filter_map(|(item, _)| {
                    Bar::item(&self.ctx, item, parts, clock_state, selected_clock)
                })
                .collect();
            let row = rect()
                .tw(
                    &tokens,
                    &[
                        flex_row(),
                        items_center(),
                        gap(space::BAR_GAP),
                        h(Dim::Box8),
                    ],
                )
                .children(children);
            let row = match position {
                Some(position) => row.position(position),
                None => row,
            };
            if has_spring {
                row.width(Size::px(budget as f32)).content(Content::Flex)
            } else {
                row
            }
        };
        let left = zone(
            left,
            side_budget,
            Some(Position::new_absolute().top(0.0).left(0.0)),
        );
        let right = zone(
            right,
            side_budget,
            Some(Position::new_absolute().top(0.0).right(0.0)),
        );
        let middle = zone(center, centre_budget, None);
        // The middle row is centred in the bar's width: a full-width row that centres what it holds.
        let middle = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .width(Size::fill())
            .tw(
                &tokens,
                &[flex_row(), bingux_ui::style::center(), h(Dim::Box8)],
            )
            .child(middle);
        let chrome = self.ctx.config().context.chrome();
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .maybe(chrome, |bar| {
                bar.tw(&tokens, &[bg(Paint::Desk(DeskPaint::Bar))])
            })
            .maybe_child(chrome.then(|| self.divider(&tokens)))
            .child(super::menus::MenuHost {
                ctx: self.ctx.clone(),
            })
            .child(left)
            .child(middle)
            .child(right)
            .into_element()
    }

    /// One item of a zone: the bar draws it in its zone and the More popup in its list.
    pub(crate) fn item(
        ctx: &Ctx,
        item: &layout::Item,
        parts: &Parts,
        clock_state: &Clock,
        selected_clock: bool,
    ) -> Option<bingux_ui::embed::view::Element> {
        use layout::Item;
        Some(match item {
            Item::Search => search(ctx, parts.faces.get("search")),
            Item::Clock => clock(ctx, clock_state, selected_clock, parts.faces.get("clock")),
            Item::Control(control) => Bar::control(ctx, *control, parts)?,
            Item::Spacer(width) => rect()
                .width(Size::px(*width as f32))
                .height(Size::px(1.0))
                .into_element(),
            Item::Spring => rect()
                .width(Size::flex(1.0))
                .min_width(Size::px(layout::SPRING_MIN as f32))
                .height(Size::px(1.0))
                .into_element(),
            Item::Label(text) => decoration(&tokens_now(), None, Some(text)),
            Item::Icon(name) => decoration(&tokens_now(), Some(name), None),
        })
    }
}

/// The workspace button (`WorkspaceWidget.qml`): the grid icon and "N · Name" of the active workspace, 8 px in from each side,
/// which opens the list of workspaces.
fn workspaces_button(ctx: &Ctx, parts: &Parts) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let press = Rc::clone(&actions);
    let face = parts.workspace_face();
    let label = crate::model::workspace_label(&parts.workspaces);
    pill([face_view(&face, &label, "view-grid-symbolic")])
        .horizontal_padding(S2)
        .selected(parts.open.contains(&Panel::Workspaces))
        .on_area(area(&actions, Slot::Workspaces))
        .on_hover(hover(&actions, Slot::Workspaces))
        .on_press(label, move |()| press.press(Slot::Workspaces))
        .into_element()
}

/// A decoration: a symbolic icon or a text, 6 px in from each side (`DesktopDecoration.qml`, `WidgetFace.qml`).
fn decoration(
    tokens: &bingux_ui::theme::Tokens,
    icon_name: Option<&String>,
    text: Option<&String>,
) -> bingux_ui::embed::view::Element {
    let mut row = rect()
        .padding(bingux_ui::embed::view::Gaps::new(0.0, 6.0, 0.0, 6.0))
        .tw(tokens, &[flex_row(), items(Align::Center), h(Dim::Box8)]);
    if let Some(name) = icon_name {
        row = row.child(icon(name));
    }
    if let Some(text) = text {
        row = row.child(
            rect().max_width(Size::px(220.0)).child(
                bingux_ui::style::DESK_TEXT
                    .label(tokens, text.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            ),
        );
    }
    row.into_element()
}

/// The built-in glyph of a Tailscale item that names no icon: a 16 px square holding a stem, a bar and three dots in the accent
/// (`Tray.qml`), as the rectangles it is drawn from, `(x, y, width, height, radius)`.
fn tray_glyph() -> bingux_ui::embed::view::Element {
    const PARTS: [(f32, f32, f32, f32, f32); 5] = [
        (8.0, 4.0, 2.0, 10.0, 0.0),
        (3.0, 12.0, 12.0, 2.0, 0.0),
        (7.0, 1.0, 5.0, 5.0, 2.5),
        (0.0, 11.0, 5.0, 5.0, 2.5),
        (13.0, 11.0, 5.0, 5.0, 2.5),
    ];
    let tokens = tokens_now();
    let accent = Paint::Accent.color(&tokens);
    rect()
        .width(Size::px(16.0))
        .height(Size::px(16.0))
        .children(PARTS.map(|(x, y, width, height, radius)| {
            rect()
                .position(Position::new_absolute().top(y).left(x))
                .width(Size::px(width))
                .height(Size::px(height))
                .corner_radius(radius)
                .background(accent)
                .into_element()
        }))
        .into_element()
}

/// One icon of the tray: a 32 px control that answers the three buttons and the wheel (`Tray.qml`).
fn tray_item(
    ctx: &Ctx,
    item: &TrayItem,
    selected: bool,
    custom: Option<&layout::Face>,
) -> bingux_ui::embed::view::Element {
    let actions = Rc::clone(ctx.actions());
    let key = item.key.clone();
    let (press, middle, secondary, wheel) = (
        Rc::clone(&actions),
        Rc::clone(&actions),
        Rc::clone(&actions),
        Rc::clone(&actions),
    );
    let (k1, k2, k3, k4) = (key.clone(), key.clone(), key.clone(), key.clone());
    let glyph = if item.fallback_glyph {
        tray_glyph()
    } else if let Some((width, height, pixels)) = &item.pixmap {
        bingux_ui::app_icon::pixmap_icon(*width, *height, pixels, IconSize::Control).into_element()
    } else if item.icon.is_empty() {
        bingux_ui::app_icon::app_icon("application-x-executable", IconSize::Control).into_element()
    } else {
        bingux_ui::app_icon::app_icon(item.icon.clone(), IconSize::Control).into_element()
    };
    // A face: the item's own icon unless a person chose one, and its name unless a person chose a text (`Tray.qml:197-206`).
    let (glyph, pad) = match custom {
        Some(face) => {
            let own = (!item.icon.is_empty()).then_some(item.icon.as_str());
            (
                face_view(face, &item.name, own.unwrap_or("application-x-executable")),
                primary(),
            )
        }
        None => (glyph, S2),
    };
    pill([glyph])
        .horizontal_padding(pad)
        .selected(selected)
        .on_area(area(&actions, Slot::Tray(key.clone())))
        .on_hover(hover(&actions, Slot::Tray(key)))
        .on_secondary(move |()| secondary.tray_click(&k3, TrayClick::Secondary))
        .on_middle(move |()| middle.tray_click(&k2, TrayClick::Middle))
        .on_wheel(TRAY_WHEEL, move |delta: f64| wheel.tray_scroll(&k4, delta))
        .on_press(item.name.clone(), move |()| {
            press.tray_click(&k1, TrayClick::Primary)
        })
        .into_element()
}
