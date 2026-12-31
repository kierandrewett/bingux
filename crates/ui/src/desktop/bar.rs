//! The top bar's controls: `BarControlSurface.qml`, `Pill.qml` and the bar style of
//! `IconButton.qml`.
//!
//! A bar control is a 32 px tall target with its face inset 3 px on every side and rounded by
//! 5, so the pointer target keeps the bar's full height while the painted tile floats in it.
//! The face is clear at rest, the hover layer under the pointer or keyboard focus, the press
//! layer while down, and the elevated card while selected (a menu the control opened).

use freya::prelude::*;

use crate::component::ComponentName;

use super::control::{ControlState, control_surface};
use super::symbolic::symbolic_icon;
use super::tooltip::AnchorRect;
use crate::controls::press::use_press;
use crate::focus::use_takes_hand_off;
use crate::motion::Focusable;
use crate::motion::use_tween_curve;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, use_enabled, use_tokens};
use crate::wheel::WheelStep;

/// The wheel over a tray icon: 120 units a notch, a touchpad's delta as it is, handed to the item as the QML's `angleDelta.y`
/// (`Tray.qml:316`).
pub const TRAY_WHEEL: WheelStep = WheelStep::pixels(120.0);

/// The side of a person's picture in a control: the glyph's box (`IconButton.qml:62-77`), 24 px.
const PICTURE_SIDE: f32 = 24.0;

/// What a bar control's face shows (`BarControlSurface.qml:4-7`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BarState {
    pub hovered: bool,
    pub pressed: bool,
    pub selected: bool,
    pub focused: bool,
}

impl BarState {
    /// The face's fill (`BarControlSurface.qml:12`): pressed, else hovered or focused, else
    /// selected, else nothing.
    pub fn paint(self) -> Paint {
        if self.pressed {
            Paint::Desk(DeskPaint::Pressed)
        } else if self.hovered || self.focused {
            Paint::Desk(DeskPaint::Hover)
        } else if self.selected {
            Paint::Desk(DeskPaint::Elevated)
        } else {
            Paint::Transparent
        }
    }
}

/// A bar control's target and face around `content` (`BarControlSurface.qml`): 32 px high, the
/// face inset 3 px and rounded by 5, with `content` centred in it. Put a [`pill`] or an icon in
/// it; it is as wide as its content and `horizontal_padding`, or `width` when set.
pub fn bar_control_surface(state: BarState, content: impl Into<Element>) -> BarControlSurface {
    BarControlSurface {
        state,
        content: content.into(),
        padding: Space::new(0.0, 0.0),
        width: None,
        fill_width: false,
        focus: None,
    }
}

/// See [`bar_control_surface`].
#[derive(PartialEq)]
pub struct BarControlSurface {
    state: BarState,
    content: Element,
    padding: Space,
    width: Option<Dim>,
    fill_width: bool,
    focus: Option<Focus>,
}

impl BarControlSurface {
    /// Draw the keyboard focus ring inside the face while `focus` is keyboard focus. The QML
    /// shows focus as the hover layer alone; the ring is added so a keyboard user sees it on
    /// any wallpaper, and it is drawn inside the face so a tight buffer never clips it.
    pub fn focus(mut self, focus: Focus) -> Self {
        self.focus = Some(focus);
        self
    }

    /// Room beside the content inside the face. The QML pill's `horizontalPadding` (6 px) is
    /// this and the 3 px inset together: pass the difference, [`space::BAR_PAD`] less
    /// [`space::BAR_INSET`] (3 px).
    pub fn face_padding(mut self, padding: Space) -> Self {
        self.padding = padding;
        self
    }

    /// A fixed width, such as the icon button's 32 px square.
    pub fn width(mut self, width: Dim) -> Self {
        self.width = Some(width);
        self
    }

    /// As wide as the parent gives (`panelLayout`).
    pub fn fill_width(mut self) -> Self {
        self.fill_width = true;
        self
    }
}

impl Component for BarControlSurface {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .component("BarControlSurface")
            .tw(&tokens, &[h(Dim::Box8), p(space::BAR_INSET)])
            .maybe(self.width.is_some(), |outer| {
                outer.tw(&tokens, &[w(self.width.unwrap_or(Dim::Box8))])
            })
            .maybe(self.fill_width, |outer| outer.tw(&tokens, &[w_full()]))
            .child({
                let face = rect()
                    .tw(
                        &tokens,
                        &[
                            h_full(),
                            center(),
                            px(self.padding),
                            rounded(Radius::Bar),
                            bg(self.state.paint()),
                        ],
                    )
                    .maybe(self.fill_width || self.width.is_some(), |face| {
                        face.tw(&tokens, &[w_full()])
                    })
                    .child(self.content.clone());
                match self.focus {
                    Some(focus) => face.focusable_inside(focus),
                    None => face,
                }
            })
    }
}

/// A pill of the bar (`Pill.qml`): children in a row 8 px apart, centred in a bar control
/// 6 px from its ends. A pill that is `interactive` shows the hover layer under the pointer and
/// takes the press; `selected` raises it to the elevated card while its menu is open.
pub fn pill(children: impl IntoIterator<Item = Element>) -> Pill {
    Pill {
        children: children.into_iter().collect(),
        spacing: S2,
        interactive: false,
        selected: false,
        pressed: false,
        panel_layout: false,
        horizontal_padding: space::BAR_PAD,
        label: None,
        on_press: None,
        on_hover: None,
        on_secondary: None,
        on_middle: None,
        on_wheel: None,
        on_area: None,
    }
}

/// See [`pill`].
#[derive(PartialEq)]
pub struct Pill {
    children: Vec<Element>,
    spacing: Space,
    interactive: bool,
    selected: bool,
    pressed: bool,
    panel_layout: bool,
    horizontal_padding: Space,
    label: Option<String>,
    on_press: Option<EventHandler<()>>,
    on_hover: Option<EventHandler<Option<AnchorRect>>>,
    on_secondary: Option<EventHandler<()>>,
    on_middle: Option<EventHandler<()>>,
    on_wheel: Option<(WheelStep, EventHandler<f64>)>,
    on_area: Option<EventHandler<AnchorRect>>,
}

impl Pill {
    /// The gap between children, 8 px by default (`Pill.spacing` is the row's).
    pub fn item_gap(mut self, spacing: Space) -> Self {
        self.spacing = spacing;
        self
    }

    /// Track the pointer: the hover layer and the pointer cursor target.
    pub fn interactive(mut self) -> Self {
        self.interactive = true;
        self
    }

    /// Show the elevated card of a pill whose popup is open.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Show the press layer without a press (a pill held down by a drag).
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    /// Fill the parent's width and grow with the row, at least 32 px (a pill in a panel).
    pub fn panel_layout(mut self) -> Self {
        self.panel_layout = true;
        self
    }

    /// The room between the target's edge and the content: 6 px (`Theme.barControlPadding`).
    pub fn horizontal_padding(mut self, padding: Space) -> Self {
        self.horizontal_padding = padding;
        self
    }

    /// Run `on_press` when the pill is clicked or activated from the keyboard. The pill is
    /// then a button named `label` for assistive technology, and it is interactive.
    pub fn on_press(
        mut self,
        label: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) -> Self {
        self.label = Some(label.into());
        self.on_press = Some(on_press.into());
        self.interactive = true;
        self
    }

    /// Told where the pill is (in the coordinates of the surface it is drawn on) when the pointer
    /// arrives, and `None` when it leaves: what a host needs to hang a tooltip under it.
    pub fn on_hover(mut self, on_hover: impl Into<EventHandler<Option<AnchorRect>>>) -> Self {
        self.on_hover = Some(on_hover.into());
        self.interactive = true;
        self
    }

    /// Run `on_secondary` when the secondary (right) button is released over the pill.
    pub fn on_secondary(mut self, on_secondary: impl Into<EventHandler<()>>) -> Self {
        self.on_secondary = Some(on_secondary.into());
        self.interactive = true;
        self
    }

    /// Run `on_middle` when the middle button is released over the pill.
    pub fn on_middle(mut self, on_middle: impl Into<EventHandler<()>>) -> Self {
        self.on_middle = Some(on_middle.into());
        self.interactive = true;
        self
    }

    /// Told what the wheel is worth when it turns over the pill: the units of `step`, positive when the wheel turns
    /// away from the person (the sign of the QML's `angleDelta.y`). `step` is the surface's own rule: the tray's is
    /// [`TRAY_WHEEL`], 120 a notch as `Tray.qml` passes it to the item.
    pub fn on_wheel(mut self, step: WheelStep, on_wheel: impl Into<EventHandler<f64>>) -> Self {
        self.on_wheel = Some((step, on_wheel.into()));
        self
    }

    /// Told the pill's box (in the coordinates of the surface it is drawn on) whenever it changes: where a popup
    /// opened by something other than a click hangs from.
    pub fn on_area(mut self, on_area: impl Into<EventHandler<AnchorRect>>) -> Self {
        self.on_area = Some(on_area.into());
        self
    }
}

impl Component for Pill {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let mut area = use_state(Area::default);
        let hover_in = self.on_hover.clone();
        let hover_out = self.on_hover.clone();
        let secondary = self.on_secondary.clone();
        let middle = self.on_middle.clone();
        let wheel = self.on_wheel.clone();
        let on_area = self.on_area.clone();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let enabled = use_enabled(true);
        let state = BarState {
            hovered: self.interactive && enabled && hovering(),
            pressed: self.pressed || (enabled && pressing()),
            selected: self.selected,
            focused: self.on_press.is_some() && focus() == Focus::Keyboard,
        };
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        // `Pill.qml:39-46`: a soft shadow under the content, none in the flat palette.
        let shadow_colour = DeskPaint::ContentShadow.color(&tokens);
        let row = rect()
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), gap(self.spacing)],
            )
            .maybe(shadow_colour.a() > 0, |row| {
                row.text_shadow(TextShadow::new(
                    shadow_colour,
                    (CONTENT_SHADOW.x, CONTENT_SHADOW.y),
                    f64::from(CONTENT_SHADOW.blur / 3.0),
                ))
            })
            .children(self.children.iter().cloned());
        let surface = bar_control_surface(state, row).face_padding(Space::new(
            (self.horizontal_padding.fixed_px() - space::BAR_INSET.fixed_px()).max(0.0),
            0.0,
        ));
        let surface = if self.on_press.is_some() {
            surface.focus(focus())
        } else {
            surface
        };
        let surface = if self.panel_layout {
            surface.fill_width()
        } else {
            surface
        };
        // What a press does: take it as a tap of the pressed state, run the action and take the focus.
        let press_handler = EventHandler::new(move |event: Event<PressEventData>| {
            event.stop_propagation();
            if press.tap(&event)
                && let Some(on_press) = &on_press
            {
                on_press.call(());
                a11y_id.request_focus();
            }
        });
        let pointer_press = (self.on_press.is_some() && enabled).then(|| press_handler.clone());
        rect()
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some(on_area) = &on_area {
                    on_area.call(AnchorRect::of(&event.area));
                }
                area.set_if_modified(event.area);
            })
            .maybe(wheel.is_some(), |pill| {
                pill.on_wheel(move |event: Event<WheelEventData>| {
                    if let Some((step, wheel)) = &wheel {
                        wheel.call(step.units(event.source, event.delta_y));
                    }
                })
            })
            .component("Pill")
            .maybe(self.panel_layout, |pill| {
                pill.tw(&tokens, &[w_full(), min_h(Dim::Box8)])
            })
            .maybe(self.on_press.is_some(), |pill| {
                pill.a11y_id(a11y_id)
                    .a11y_focusable(enabled)
                    .a11y_enabled(enabled)
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_alt(self.label.clone().unwrap_or_default())
            })
            .maybe(self.interactive && enabled, |pill| {
                pill.on_pointer_enter(move |_| {
                    hovering.set(true);
                    if let Some(on_hover) = &hover_in {
                        on_hover.call(Some(AnchorRect::of(&area.peek())));
                    }
                })
                .on_pointer_leave(move |_| {
                    hovering.set(false);
                    pressing.set_if_modified(false);
                    if let Some(on_hover) = &hover_out {
                        on_hover.call(None);
                    }
                })
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    if !event.data().is_primary() {
                        return;
                    }
                    event.stop_propagation();
                    pressing.set(true);
                    press.begin(&event, None);
                })
                .on_global_pointer_move(move |event: Event<PointerEventData>| {
                    press.moved(&event);
                })
                .on_global_pointer_up(move |_| {
                    press.release();
                    pressing.set_if_modified(false);
                })
            })
            .maybe(self.on_press.is_some() && enabled, |pill| {
                pill.on_press(press_handler.clone()).on_key_down(
                    move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            if let Some(on_press) = &key_press {
                                on_press.call(());
                            }
                        }
                    },
                )
            })
            // One handler for every button: `on_press` above has put its own on the same event, and an element keeps one.
            .maybe(secondary.is_some() || middle.is_some(), |pill| {
                pill.on_pointer_press(move |event: Event<PointerEventData>| {
                    let button = event.data().button();
                    match button {
                        Some(MouseButton::Right) => {
                            if let Some(secondary) = &secondary {
                                event.stop_propagation();
                                secondary.call(());
                            }
                        }
                        Some(MouseButton::Middle) => {
                            if let Some(middle) = &middle {
                                event.stop_propagation();
                                middle.call(());
                            }
                        }
                        _ => {
                            if let Some(press) = &pointer_press {
                                let pressed = event.try_map(|data| match data {
                                    PointerEventData::Mouse(mouse)
                                        if mouse.button == Some(MouseButton::Left) =>
                                    {
                                        Some(PressEventData::Mouse(mouse))
                                    }
                                    PointerEventData::Touch(touch) => {
                                        Some(PressEventData::Touch(touch))
                                    }
                                    _ => None,
                                });
                                if let Some(pressed) = pressed {
                                    press.call(pressed);
                                }
                            }
                        }
                    }
                })
            })
            .child(surface)
    }
}

/// A square icon button (`IconButton.qml`): a 32 px target holding a 16 px symbolic icon that
/// shrinks to 88 % while it is down (80 ms, out cubic). On the bar ([`DeskIconButton::bar`]) its
/// face is a bar control's; elsewhere it is the control centre's surface, rounded by 8.
pub fn desk_icon_button(
    icon: impl Into<String>,
    label: impl Into<String>,
    on_press: impl Into<EventHandler<()>>,
) -> DeskIconButton {
    DeskIconButton {
        icon: icon.into(),
        label: label.into(),
        on_press: on_press.into(),
        bar: false,
        highlighted: false,
        enabled: true,
        on_hover: None,
        picture: None,
        refocus: None,
        quiet: false,
    }
}

/// See [`desk_icon_button`].
#[derive(PartialEq)]
pub struct DeskIconButton {
    icon: String,
    label: String,
    on_press: EventHandler<()>,
    bar: bool,
    highlighted: bool,
    enabled: bool,
    on_hover: Option<EventHandler<Option<AnchorRect>>>,
    picture: Option<std::path::PathBuf>,
    refocus: Option<AccessibilityId>,
    quiet: bool,
}

impl DeskIconButton {
    /// A picture in place of the glyph, 24 px round and cropped to fill (`IconButton.imageSource`): the account's. The glyph shows
    /// until the picture has loaded and when it cannot be read.
    pub fn picture(mut self, path: Option<std::path::PathBuf>) -> Self {
        self.picture = path;
        self
    }

    /// Use a bar control's face (`barStyle`).
    pub fn bar(mut self) -> Self {
        self.bar = true;
        self
    }

    /// Show the selected face (`highlighted`): a menu this button opened is up.
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The glyph rests in `muted` and takes the text ink while the pointer is over the button (`SearchOverlay.qml:1187`'s clear
    /// button), where the default glyph is always the text ink.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Give the keyboard to the control with this id after a press instead of keeping it on the button: the clear
    /// button of a field leaves the caret in the field.
    pub fn refocus(mut self, target: AccessibilityId) -> Self {
        self.refocus = Some(target);
        self
    }

    /// Told where the button is (in window coordinates) when the pointer or the keyboard
    /// arrives at it, and `None` when they leave: what a host needs to place the tooltip
    /// of [`crate::desktop::tooltip_bubble`] under it.
    pub fn on_hover(mut self, on_hover: impl Into<EventHandler<Option<AnchorRect>>>) -> Self {
        self.on_hover = Some(on_hover.into());
        self
    }
}

impl Component for DeskIconButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let mut area = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let enabled = use_enabled(self.enabled);
        let takes_focus = use_takes_hand_off(&self.label);
        let focused = focus() == Focus::Keyboard;
        let down = enabled && pressing();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let hover_in = self.on_hover.clone();
        let hover_out = self.on_hover.clone();
        let hover_focus = self.on_hover.clone();
        let focus_after = self.refocus.unwrap_or(a11y_id);
        // `IconButton.qml:39-45`: the glyph shrinks while the button is down.
        let scale = use_tween_curve(
            if down { Desk::PRESS_SCALE } else { 1.0 },
            DeskMotion::Press.duration(&tokens),
            DeskMotion::Press.curve(),
        );
        use_side_effect_with_deps(&focused, move |&focused: &bool| {
            if let Some(on_hover) = &hover_focus
                && focused
            {
                on_hover.call(Some(AnchorRect::of(&area.peek())));
            }
        });
        // `IconButton.qml:51`: a disabled glyph is `Theme.muted`; the button is not dimmed.
        let ink = if enabled && (!self.quiet || hovering()) {
            DeskPaint::Text
        } else {
            DeskPaint::Muted
        };
        let icon = symbolic_icon(self.icon.clone())
            .size(IconSize::Control)
            .paint(Paint::Desk(ink));
        let glyph = match &self.picture {
            Some(path) => {
                // `IconButton.qml:62-77`: 24 px, round, `PreserveAspectCrop`; the glyph is what shows until it is `Ready`.
                let placeholder: Element = rect()
                    .tw(&tokens, &[w(Dim::Box6), h(Dim::Box6), center()])
                    .child(icon)
                    .into_element();
                let error = placeholder.clone();
                rect().scale(scale).child(
                    rect()
                        .tw(
                            &tokens,
                            &[w(Dim::Box6), h(Dim::Box6), rounded(Radius::Control), clip()],
                        )
                        .child(
                            ImageViewer::new(path.clone())
                                .width(Size::px(PICTURE_SIDE))
                                .height(Size::px(PICTURE_SIDE))
                                .aspect_ratio(AspectRatio::Max)
                                .image_cover(ImageCover::Center)
                                .loading_placeholder(placeholder)
                                .error_renderer(move |_: String| error.clone()),
                        ),
                )
            }
            None => rect().scale(scale).child(icon),
        };
        let face: Element = if self.bar {
            bar_control_surface(
                BarState {
                    hovered: enabled && hovering(),
                    pressed: down,
                    selected: self.highlighted,
                    focused,
                },
                glyph,
            )
            .width(Dim::Box8)
            .focus(focus())
            .into_element()
        } else {
            control_surface(
                &tokens,
                Paint::Transparent,
                ControlState {
                    hovered: hovering(),
                    pressed: pressing(),
                    selected: self.highlighted,
                    enabled,
                    focused: false,
                },
                Radius::Inner,
            )
            .tw(&tokens, &[center()])
            .child(glyph)
            .focusable_inside(focus())
            .into_element()
        };
        rect()
            .component("DeskIconButton")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_auto_focus(takes_focus && enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .tw(&tokens, &[w(Dim::Box8), h(Dim::Box8)])
            .on_sized(move |event: Event<SizedEventData>| area.set_if_modified(event.area))
            .maybe(enabled, |button| {
                button
                    .on_pointer_enter(move |_| {
                        hovering.set(true);
                        if let Some(on_hover) = &hover_in {
                            on_hover.call(Some(AnchorRect::of(&area.peek())));
                        }
                    })
                    .on_pointer_leave(move |_| {
                        hovering.set(false);
                        pressing.set_if_modified(false);
                        if let Some(on_hover) = &hover_out {
                            on_hover.call(None);
                        }
                    })
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        event.stop_propagation();
                        pressing.set(true);
                        press.begin(&event, None);
                    })
                    .on_global_pointer_move(move |event: Event<PointerEventData>| {
                        press.moved(&event);
                    })
                    .on_global_pointer_up(move |_| {
                        press.release();
                        pressing.set_if_modified(false);
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if press.tap(&event) {
                            on_press.call(());
                            focus_after.request_focus();
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            key_press.call(());
                        }
                    })
            })
            .child(face)
    }
}
