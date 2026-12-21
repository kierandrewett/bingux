//! The control centre's row, tile and state message: `ControlRow.qml` and `StateMessage.qml`.
//!
//! A [`ControlRow`] is one thing in three shapes. A **row** is 40 px high (56 with a subtitle, a badge or a tile surface),
//! an 18 px icon 12 px from the edge, a title and a subtitle that scroll when they do not fit, and a trailing part:
//! a value, an action, a switch, a tick or a chevron. A **tile** is 104 px high (a compact one 84, or 96 with a subtitle)
//! on the elevated surface, 12 px round, with the icon and the trailing controls on one line and the title under them.
//! A row that is [`passive`](ControlRow::passive) takes no hover, no focus and no press of its own, so only the switch
//! or chevron inside it is a control.
//!
//! A [`StateMessage`] is the one treatment of "nothing here", "still loading" and "that failed": a glyph or a spinner, a
//! title, a detail line and an action.

use freya::prelude::*;

use crate::component::ComponentName;

use super::control::{ControlState, control_switch, state_fill};
use super::marquee::marquee_text;
use super::symbolic::symbolic_icon;
use crate::controls::press::use_press;
use crate::controls::{SpinnerSize, spinner};
use crate::motion::{Focusable, use_tween_curve};
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, use_enabled, use_tokens};
use crate::typography::{Ink, TextStyle};

/// The padding of a regular tile and of a compact one (`Theme.controlTilePadding`, `Theme.compactTilePadding`).
const TILE_PAD: f32 = 16.0;
const COMPACT_TILE_PAD: f32 = 12.0;

/// The shape of a row (`ControlRow.tileLayout`, `compactTile`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowShape {
    /// A line: 40 px, or 56 with a subtitle.
    #[default]
    Line,
    /// A tile of the quick controls: 104 px.
    Tile,
    /// A short tile: 84 px, or 96 with a subtitle.
    CompactTile,
}

/// A row or a tile of the control centre. See the module doc.
#[derive(PartialEq)]
pub struct ControlRow {
    title: String,
    subtitle: String,
    icon: String,
    shape: RowShape,
    surface: bool,
    badge: bool,
    selected: bool,
    destructive: bool,
    chevron: bool,
    rotation: f32,
    passive: bool,
    enabled: bool,
    value: String,
    action: Option<(String, EventHandler<()>)>,
    toggle: Option<(bool, EventHandler<bool>)>,
    toggle_enabled: bool,
    on_press: Option<EventHandler<()>>,
    on_navigate: Option<EventHandler<()>>,
    height: Option<f32>,
}

/// A row titled `title`.
pub fn control_row(title: impl Into<String>) -> ControlRow {
    ControlRow {
        title: title.into(),
        subtitle: String::new(),
        icon: String::new(),
        shape: RowShape::Line,
        surface: false,
        badge: false,
        selected: false,
        destructive: false,
        chevron: false,
        rotation: 0.0,
        passive: false,
        enabled: true,
        value: String::new(),
        action: None,
        toggle: None,
        toggle_enabled: true,
        on_press: None,
        on_navigate: None,
        height: None,
    }
}

impl ControlRow {
    /// A height other than the shape's own, as the QML sets one on a row (`implicitHeight: 48` on the Tailscale page's
    /// current exit node).
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// A symbolic icon, by file name.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = icon.into();
        self
    }

    pub fn shape(mut self, shape: RowShape) -> Self {
        self.shape = shape;
        self
    }

    /// The elevated surface of a tile on a line (`tileSurface`): a wide tile.
    pub fn surface(mut self) -> Self {
        self.surface = true;
        self
    }

    /// The icon on a 30 px badge (`leadingBadge`): a connection or a device.
    pub fn badge(mut self) -> Self {
        self.badge = true;
        self
    }

    /// The device in use: a quiet fill and a tick, or an accent icon on a tile.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// An action that ends or interrupts something: the icon and the title go danger and the row takes a faint tint.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// A chevron: the row opens something. On an interactive row it is a 12 px mark and the row is the control; on a
    /// passive one it is a button of its own, which runs [`on_navigate`](Self::on_navigate).
    pub fn chevron(mut self) -> Self {
        self.chevron = true;
        self
    }

    /// The chevron's turn in degrees, which follows the value over 120 ms (an open section is 90).
    pub fn rotation(mut self, degrees: f32) -> Self {
        self.rotation = degrees;
        self
    }

    /// Takes no hover, no focus and no press as a whole (`rowInteractive: false`).
    pub fn passive(mut self) -> Self {
        self.passive = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A value in small muted type before the other trailing parts.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    /// A button in the trailing part, 32 px high.
    pub fn action(
        mut self,
        label: impl Into<String>,
        on_action: impl Into<EventHandler<()>>,
    ) -> Self {
        self.action = Some((label.into(), on_action.into()));
        self
    }

    /// A switch in the trailing part.
    pub fn toggle(mut self, on: bool, on_toggle: impl Into<EventHandler<bool>>) -> Self {
        self.toggle = Some((on, on_toggle.into()));
        self
    }

    pub fn toggle_enabled(mut self, enabled: bool) -> Self {
        self.toggle_enabled = enabled;
        self
    }

    /// Runs when an interactive row is pressed.
    pub fn on_press(mut self, on_press: impl Into<EventHandler<()>>) -> Self {
        self.on_press = Some(on_press.into());
        self
    }

    /// Runs when the chevron button of a passive row is pressed.
    pub fn on_navigate(mut self, on_navigate: impl Into<EventHandler<()>>) -> Self {
        self.on_navigate = Some(on_navigate.into());
        self
    }

    fn tile(&self) -> bool {
        self.shape != RowShape::Line
    }

    fn line_height(&self) -> f32 {
        if let Some(height) = self.height {
            return height;
        }
        match self.shape {
            RowShape::Tile => 104.0,
            RowShape::CompactTile if self.subtitle.is_empty() => 84.0,
            RowShape::CompactTile => 96.0,
            RowShape::Line if self.surface || self.badge || !self.subtitle.is_empty() => 56.0,
            RowShape::Line => 40.0,
        }
    }

    fn radius(&self) -> f32 {
        if self.tile() || self.surface {
            12.0
        } else if self.badge {
            10.0
        } else {
            8.0
        }
    }
}

/// A square 32 px button that holds the chevron of a passive row (`IconButton`).
#[derive(PartialEq)]
struct Chevron {
    label: String,
    on_press: EventHandler<()>,
}

impl Component for Chevron {
    fn render(&self) -> impl IntoElement {
        super::bar::desk_icon_button(
            "go-next-symbolic",
            self.label.clone(),
            self.on_press.clone(),
        )
    }
}

/// The 32 px button of a row's secondary action (`ControlRow.qml:166-188`): 12 px muted type, 7 px round.
#[derive(PartialEq)]
struct RowAction {
    label: String,
    accessible: String,
    on_press: EventHandler<()>,
}

impl Component for RowAction {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let state = ControlState {
            hovered: hovering(),
            pressed: pressing(),
            selected: false,
            enabled: true,
            focused: false,
        };
        let face = rect()
            .expanded()
            .tw(
                &tokens,
                &[
                    rounded(Radius::Segment),
                    fill(state_fill(&tokens, Color::TRANSPARENT, state)),
                    center(),
                    px(space::PAD),
                ],
            )
            .child(DESK_CAPTION.label(&tokens, self.label.clone()).max_lines(1))
            .focusable_inside(focus());
        rect()
            .component("RowAction")
            .a11y_id(a11y_id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.accessible.clone())
            .width(Size::px(
                crate::controls::text_width(&self.label, DESK_CAPTION) + 2.0 * 12.0,
            ))
            .height(Size::px(32.0))
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if press.tap(&event) {
                    on_press.call(());
                    a11y_id.request_focus();
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if is_activation_key(&event.key) {
                    event.stop_propagation();
                    key_press.call(());
                }
            })
            .child(face)
    }
}

impl Component for ControlRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let enabled = use_enabled(self.enabled);
        let interactive = !self.passive;
        let focused = interactive && focus() == Focus::Keyboard;
        let tile = self.tile();
        let turn = use_tween_curve(
            self.rotation,
            DeskMotion::Quick.duration(&tokens),
            DeskMotion::Quick.curve(),
        );

        // The surface: a tile or a wide row sits on the elevated card, a destructive row on a faint danger tint. A passive
        // line has none (`ControlRow.qml:70-77`).
        let has_surface = interactive || self.surface || tile;
        let base = if tile || self.surface {
            DeskPaint::Elevated.color(&tokens)
        } else if self.destructive {
            DeskPaint::Danger.color(&tokens).with_af32(0.1)
        } else {
            Color::TRANSPARENT
        };
        let state = ControlState {
            hovered: interactive && hovering(),
            pressed: interactive && pressing(),
            selected: self.selected && !(tile || self.surface),
            enabled: enabled && interactive,
            focused,
        };
        let surface_fill = if has_surface {
            state_fill(&tokens, base, state)
        } else {
            Color::TRANSPARENT
        };
        let ring = state.enabled && state.focused;

        let active = hovering() || focused;
        let icon_paint = if self.destructive {
            Paint::Desk(DeskPaint::Danger)
        } else if self.selected {
            Paint::Accent
        } else {
            Paint::Desk(DeskPaint::Muted)
        };
        let glyph = |inner: Element| -> Element {
            // `ControlRow.qml:111-123`: the icon box is 24 px on a tile, 30 on a badge and 18 on a line.
            let side = if tile {
                24.0
            } else if self.badge {
                30.0
            } else {
                18.0
            };
            let badge_fill = if self.badge && !tile {
                if self.selected {
                    DeskPaint::Selection.color(&tokens)
                } else {
                    DeskPaint::Elevated.color(&tokens)
                }
            } else {
                Color::TRANSPARENT
            };
            rect()
                .width(Size::px(side))
                .height(Size::px(side))
                .corner_radius(CornerRadius::new_all(if tile { 7.0 } else { 10.0 }))
                .tw(&tokens, &[center(), fill(badge_fill)])
                .maybe(!tile, |it| it.margin((0.0, 0.0, 0.0, 12.0)))
                .child(inner)
                .into_element()
        };
        let icon_element = (!self.icon.is_empty()).then(|| {
            let icon = symbolic_icon(self.icon.clone())
                .size(IconSize::Row)
                .paint(icon_paint);
            glyph(icon.into_element())
        });

        // The two lines of text.
        let title_ink = if !enabled {
            DeskPaint::Muted
        } else if self.destructive {
            DeskPaint::Danger
        } else {
            DeskPaint::Text
        };
        let title_style = TextStyle {
            ink: Ink::Desk(title_ink),
            weight: if self.badge || tile {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            },
            ..DESK_TEXT
        };
        let text = rect()
            .width(Size::flex(1.0))
            .spacing(1.0)
            .maybe(!tile && self.icon.is_empty(), |it| {
                it.margin((0.0, 0.0, 0.0, 12.0))
            })
            .child(
                marquee_text(self.title.clone())
                    .style(title_style)
                    .active(active),
            )
            .maybe_child((!self.subtitle.is_empty()).then(|| {
                marquee_text(self.subtitle.clone())
                    .style(DESK_CAPTION)
                    .active(active)
            }));

        // The trailing part: value, action, switch, tick or chevron.
        let navigation_mark = (self.chevron && interactive).then(|| {
            symbolic_icon("go-next-symbolic")
                .size(IconSize::Mark)
                .paint(Paint::Desk(DeskPaint::Muted))
        });
        let tick = (self.selected && self.toggle.is_none() && !self.chevron).then(|| {
            symbolic_icon("object-select-symbolic")
                .size(IconSize::Mark)
                .paint(Paint::Accent)
        });
        let trailing = rect()
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(if tile { 4.0 } else { 10.0 })
            .maybe(!tile, |it| it.margin((0.0, 12.0, 0.0, 0.0)))
            .maybe_child(
                (!self.value.is_empty())
                    .then(|| DESK_CAPTION.label(&tokens, self.value.clone()).max_lines(1)),
            )
            .maybe_child(self.action.as_ref().map(|(label, handler)| RowAction {
                label: label.clone(),
                accessible: format!("{label} {}", self.title),
                on_press: handler.clone(),
            }))
            .maybe_child(self.toggle.as_ref().map(|(on, handler)| {
                control_switch(*on, handler.clone()).enabled(self.toggle_enabled && enabled)
            }))
            .maybe_child(navigation_mark.map(|mark| rect().rotate(turn).child(mark)))
            .maybe_child(tick)
            .maybe_child((self.chevron && !interactive).then(|| {
                Chevron {
                    label: format!("{} settings", self.title),
                    on_press: self
                        .on_navigate
                        .clone()
                        .unwrap_or_else(|| EventHandler::new(|()| {})),
                }
            }));

        let body: Element = if tile {
            let pad = if self.shape == RowShape::CompactTile {
                COMPACT_TILE_PAD
            } else {
                TILE_PAD
            };
            // `ControlRow.qml:87-130`: a grid from the top of the padded box, the icon and the controls on its first row and
            // the labels (title and subtitle, 1 px apart) on its second, 8 px below. The tile does not centre its content: a
            // taller face runs over the bottom padding.
            rect()
                .expanded()
                .padding(pad)
                .spacing(8.0)
                .child(
                    rect()
                        .horizontal()
                        .width(Size::fill())
                        .cross_align(Alignment::Center)
                        .main_align(Alignment::SpaceBetween)
                        .maybe_child(icon_element)
                        .child(trailing),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .spacing(1.0)
                        .child(
                            marquee_text(self.title.clone())
                                .style(title_style)
                                .active(active),
                        )
                        .maybe_child((!self.subtitle.is_empty()).then(|| {
                            marquee_text(self.subtitle.clone())
                                .style(DESK_CAPTION)
                                .active(active)
                        })),
                )
                .into_element()
        } else {
            rect()
                .expanded()
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(10.0)
                .maybe_child(icon_element)
                .child(text)
                .child(trailing)
                .into_element()
        };

        let accessible = if self.subtitle.is_empty() {
            self.title.clone()
        } else {
            format!("{}, {}", self.title, self.subtitle)
        };
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        rect()
            .component("ControlRow")
            .a11y_id(a11y_id)
            .a11y_focusable(interactive && enabled)
            .a11y_enabled(enabled)
            .a11y_role(if interactive {
                AccessibilityRole::Button
            } else {
                AccessibilityRole::GenericContainer
            })
            .a11y_alt(accessible)
            .width(Size::fill())
            .height(Size::px(self.line_height()))
            .corner_radius(CornerRadius::new_all(self.radius()))
            .tw(&tokens, &[fill(surface_fill)])
            .maybe(ring, |it| {
                it.tw(&tokens, &[border(Line::Edge(Paint::Accent))])
            })
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .maybe(interactive && enabled, |it| {
                it.on_pointer_down(move |event: Event<PointerEventData>| {
                    pressing.set(true);
                    press.begin(&event, None);
                })
                .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
                .on_global_pointer_up(move |_| {
                    press.release();
                    pressing.set_if_modified(false);
                })
                .on_press(move |event: Event<PressEventData>| {
                    if press.tap(&event) {
                        if let Some(on_press) = &on_press {
                            on_press.call(());
                        }
                        a11y_id.request_focus();
                    }
                })
                .on_key_down(move |event: Event<KeyboardEventData>| {
                    if is_activation_key(&event.key)
                        && let Some(on_press) = &key_press
                    {
                        event.stop_propagation();
                        on_press.call(());
                    }
                })
            })
            .child(body)
    }
}

/// What a message stands for (`StateMessage.tone`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    /// Empty or loading.
    #[default]
    Neutral,
    Success,
    Warning,
    Danger,
}

/// "Nothing here", "still loading" or "that failed" (`StateMessage.qml`). See the module doc.
#[derive(PartialEq)]
pub struct StateMessage {
    title: String,
    detail: String,
    icon: String,
    tone: Tone,
    loading: bool,
    compact: bool,
    fill: bool,
    action: Option<(String, EventHandler<()>)>,
}

/// A message titled `title`.
pub fn state_message(title: impl Into<String>) -> StateMessage {
    StateMessage {
        title: title.into(),
        detail: String::new(),
        icon: String::new(),
        tone: Tone::Neutral,
        loading: false,
        compact: false,
        fill: false,
        action: None,
    }
}

impl StateMessage {
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// Overrides the tone's own glyph.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = icon.into();
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// A spinner in place of the glyph.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    /// A leading glyph and left-aligned text, for a message inside a list.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Takes all the height it is given and centres the message in it.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    pub fn action(
        mut self,
        label: impl Into<String>,
        on_action: impl Into<EventHandler<()>>,
    ) -> Self {
        self.action = Some((label.into(), on_action.into()));
        self
    }
}

impl Component for StateMessage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let tone_ink = match self.tone {
            Tone::Danger => DeskPaint::Danger,
            Tone::Warning => DeskPaint::Warning,
            Tone::Success => DeskPaint::Success,
            Tone::Neutral => DeskPaint::Muted,
        };
        let icon = if !self.icon.is_empty() {
            self.icon.clone()
        } else {
            match self.tone {
                Tone::Danger => "dialog-error-symbolic",
                Tone::Warning => "dialog-warning-symbolic",
                Tone::Success => "object-select-symbolic",
                Tone::Neutral => "",
            }
            .to_owned()
        };
        let has_glyph = self.loading || !icon.is_empty();
        let inset = if self.compact { 12.0 } else { 20.0 };
        let glyph_side = if self.compact { 16.0 } else { 28.0 };
        let title_ink = if self.tone == Tone::Neutral && self.compact {
            DeskPaint::Muted
        } else {
            DeskPaint::Text
        };
        let title_style = TextStyle {
            size: if self.compact {
                TextSize::Sm
            } else {
                TextSize::Md
            },
            weight: if self.compact {
                FontWeight::NORMAL
            } else {
                FontWeight::SEMI_BOLD
            },
            ink: Ink::Desk(title_ink),
            ..DESK_TEXT
        };
        let align = if self.compact {
            TextAlign::Left
        } else {
            TextAlign::Center
        };
        let glyph = has_glyph.then(|| {
            let inner: Element = if self.loading {
                spinner(if self.compact {
                    SpinnerSize::Small
                } else {
                    SpinnerSize::Large
                })
                .into_element()
            } else {
                symbolic_icon(icon.clone())
                    .size(if self.compact {
                        IconSize::Control
                    } else {
                        IconSize::Large
                    })
                    .paint(Paint::Desk(tone_ink))
                    .into_element()
            };
            rect()
                .width(Size::px(glyph_side))
                .height(Size::px(glyph_side))
                .tw(&tokens, &[center()])
                .child(inner)
        });
        let lines = rect()
            .width(Size::flex(1.0))
            .spacing(4.0)
            .maybe_child((!self.title.is_empty()).then(|| {
                title_style
                    .paragraph(&tokens, self.title.clone())
                    .text_align(align)
                    .width(Size::fill())
            }))
            .maybe_child((!self.detail.is_empty()).then(|| {
                DESK_CAPTION
                    .paragraph(&tokens, self.detail.clone())
                    .text_align(align)
                    .width(Size::fill())
            }))
            .maybe_child(self.action.as_ref().map(|(label, handler)| {
                rect()
                    .margin((4.0, 0.0, 0.0, 0.0))
                    .maybe(!self.compact, |it| it.cross_align(Alignment::Center))
                    .child(super::control::desk_button(label.clone(), handler.clone()))
            }));
        let layout = if self.compact {
            rect()
                .horizontal()
                .content(Content::Flex)
                .width(Size::fill())
                .spacing(8.0)
                .maybe_child(glyph)
                .child(lines)
        } else {
            rect()
                .width(Size::fill())
                .cross_align(Alignment::Center)
                .spacing(8.0)
                .maybe_child(glyph)
                .child(lines)
        };
        let accessible = if self.detail.is_empty() {
            self.title.clone()
        } else {
            format!("{}. {}", self.title, self.detail)
        };
        rect()
            .component("StateMessage")
            .a11y_role(if self.tone == Tone::Danger {
                AccessibilityRole::Alert
            } else {
                AccessibilityRole::Label
            })
            .a11y_alt(accessible)
            .width(Size::fill())
            .maybe(self.fill, |it| {
                it.height(Size::fill()).main_align(Alignment::Center)
            })
            .padding(inset)
            .child(layout)
    }
}

/// A titled run of rows (`ControlCentreDetails.qml: DetailSection`): a 12 px medium muted title 4 px from the edge, then
/// the rows 2 px apart.
pub fn list_section(title: impl Into<String>, rows: Vec<Element>) -> ListSection {
    ListSection {
        title: title.into(),
        rows,
    }
}

/// See [`list_section`].
pub struct ListSection {
    title: String,
    rows: Vec<Element>,
}

/// Rows are elements, which cannot be compared: a section draws again whenever its owner does.
impl PartialEq for ListSection {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl Component for ListSection {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let style = TextStyle {
            size: TextSize::Dense,
            weight: FontWeight::MEDIUM,
            ink: Ink::Desk(DeskPaint::Muted),
            ..DESK_TEXT
        };
        rect()
            .component("ListSection")
            .width(Size::fill())
            .child(
                rect()
                    .margin((2.0, 0.0, 4.0, 4.0))
                    .child(style.label(&tokens, self.title.clone()).max_lines(1)),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .spacing(2.0)
                    .children(self.rows.iter().cloned()),
            )
    }
}
