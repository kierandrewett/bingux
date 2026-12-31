//! The desktop's sliders: `SeekSlider.qml` (volume, brightness, a media position) and
//! `SessionSlider.qml` (the lock screen and installer cards).
//!
//! # Seek slider
//!
//! A 36 px tall row holding a 6 px track that grows to 8 px under the pointer, a fill in the
//! text colour that turns to the accent while the slider is hovered, pressed or focused, and a
//! 16 px thumb that grows to 130 % then (110 % pressed) inside a 20 px handle. Hovering shows a
//! faint preview of the value under the pointer. A slider that can go past a limit (volume
//! over 100 %) draws the part of the track and the fill beyond it in a warning colour, with a
//! marker at the limit. The track runs between the handle's end centres, so the thumb never
//! leaves the row.

use std::cell::RefCell;
use std::rc::Rc;

use freya::prelude::*;

use crate::component::ComponentName;

use super::paint;
use crate::controls::capture::{CaptureEvent, Phase, use_capture};
use crate::controls::direction::use_direction;
use crate::motion::{Focusable, use_tween_curve};
use crate::style::*;
use crate::surface::{over, use_enabled, use_tokens};
use crate::typography::TextStyle;
use crate::wheel::{WheelRemainder, WheelStep};

/// The handle's side, `Theme.sliderHandleSize`: the thumb's travel stops half of it from each
/// end of the row.
const HANDLE: Dim = Dim::Box5;
/// The thumb's scale while the pointer or the keyboard is on the slider, and while it is pressed
/// (`SeekSlider.qml:161`).
const THUMB_ACTIVE: f32 = 1.3;
const THUMB_PRESSED: f32 = 1.1;
/// How strongly the preview of the pointer's value shows (`SeekSlider.qml:64`).
const PREVIEW_OPACITY: f32 = 0.32;
/// The opacity of a disabled slider's track and thumb (`SeekSlider.qml:39, 160`).
const DISABLED: f32 = 0.4;
/// The limit marker's width and its opacity (`SeekSlider.qml:119-125`).
const MARKER_WIDTH: f32 = 2.0;
const MARKER_OPACITY: f32 = 0.7;

/// The wheel over a volume slider: one step a notch, a step for each 40 px of a touchpad's delta, the rest kept
/// (`AudioLevel.qml:93`: `angleDelta.y / 120` or `pixelDelta.y / 40`). A step is [`VOLUME_WHEEL_SIZE`] of the level.
pub const VOLUME_WHEEL: WheelStep = WheelStep::steps(1.0, 40.0);
/// What a volume slider's wheel step is: five percent of the level (`AudioLevel.qml:18`, `wheelStep`).
pub const VOLUME_WHEEL_SIZE: f64 = 0.05;
/// The wheel over a media position: the same step rule as a volume's (`MediaControls.qml:400`).
pub const MEDIA_SEEK_WHEEL: WheelStep = WheelStep::steps(1.0, 40.0);
/// What a media position's wheel step is: five seconds (`MediaControls.qml:407`: `start + steps * 5`).
pub const MEDIA_SEEK_SECONDS: f64 = 5.0;

/// A seek slider (`SeekSlider.qml`) at `value` between 0 and 1 until [`SeekSlider::range`]
/// says otherwise. `on_moved` hears every value the person picks with the pointer or the keys;
/// the slider never moves on its own, so the owner stores the value and passes it back.
pub fn seek_slider(value: f64, on_moved: impl Into<EventHandler<f64>>) -> SeekSlider {
    SeekSlider {
        value,
        from: 0.0,
        to: 1.0,
        step: None,
        warning_from: None,
        muted: false,
        accent: Paint::Accent,
        accent_colour: None,
        enabled: true,
        width: None,
        label: None,
        on_moved: on_moved.into(),
        on_hold: None,
        wheel: None,
    }
}

/// See [`seek_slider`].
#[derive(PartialEq)]
pub struct SeekSlider {
    value: f64,
    from: f64,
    to: f64,
    step: Option<f64>,
    warning_from: Option<f64>,
    muted: bool,
    accent: Paint,
    accent_colour: Option<Color>,
    enabled: bool,
    width: Option<Dim>,
    label: Option<String>,
    on_moved: EventHandler<f64>,
    on_hold: Option<EventHandler<bool>>,
    wheel: Option<(WheelStep, f64)>,
}

impl SeekSlider {
    /// The ends of the travel (`from` and `to`).
    pub fn range(mut self, from: f64, to: f64) -> Self {
        self.from = from;
        self.to = to.max(from);
        self
    }

    /// How far an arrow key moves the value; a tenth of the range by default.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// Draw the track and fill beyond `value` in the warning colour, with a marker at it
    /// (`warningFrom`): the 100 % of a volume that goes to 150.
    pub fn warning_from(mut self, value: f64) -> Self {
        self.warning_from = Some(value);
        self
    }

    /// Draw the fill muted and without the boost zone (`muted`).
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// The colour of the fill while the slider is in use: the accent by default (`accent`).
    pub fn accent(mut self, accent: Paint) -> Self {
        self.accent = accent;
        self
    }

    /// A colour of the fill that is not a token's: a player card's, taken from its application's icon (`accent` of
    /// `SeekSlider.qml`). It wins over [`SeekSlider::accent`].
    pub fn accent_colour(mut self, accent: Color) -> Self {
        self.accent_colour = Some(accent);
        self
    }

    /// Told `true` when the pointer takes the handle and `false` when it lets it go (`pressed`), for an owner that moves
    /// the value itself while it is not held.
    pub fn on_hold(mut self, on_hold: impl Into<EventHandler<bool>>) -> Self {
        self.on_hold = Some(on_hold.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The wheel over the slider moves the value by `size` for each whole unit of `step` (`AudioLevel.qml`'s
    /// `WheelHandler`: five percent a notch; `MediaControls.qml`'s: five seconds), the rest of a turn kept for the
    /// next, and reports it as a move. A slider without it does not take the wheel.
    pub fn wheel(mut self, step: WheelStep, size: f64) -> Self {
        self.wheel = Some((step, size));
        self
    }

    /// A fixed width. Without one the slider fills the room its parent gives.
    pub fn width(mut self, width: Dim) -> Self {
        self.width = Some(width);
        self
    }

    /// What a screen reader calls the slider.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    fn fraction(&self, value: f64) -> f32 {
        if self.to > self.from {
            ((value - self.from) / (self.to - self.from)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }
}

impl Component for SeekSlider {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let mut hover_x = use_state(|| 0.0_f32);
        let mut size = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let enabled = use_enabled(self.enabled);
        let direction = use_direction();
        let keyboard = enabled && focus() == Focus::Keyboard;
        let interacting = enabled && (hovering() || pressing() || keyboard);

        // The row, the handle and the track between the handle's end centres.
        let handle = HANDLE.px();
        let measured = size.read().width();
        let width = match self.width {
            Some(width) => width.px(),
            None if measured > handle => measured,
            None => Dim::Field.px(),
        };
        let track_width = (width - handle).max(1.0);
        let centre = Dim::Control.px() / 2.0;
        let rtl = direction.is_rtl();
        // A span of the track between two fractions of the value, as (left, width) from the
        // row's left edge, mirrored in a right-to-left interface.
        let span = move |a: f32, b: f32| {
            let (a, b) = if rtl { (1.0 - b, 1.0 - a) } else { (a, b) };
            (
                handle / 2.0 + track_width * a,
                track_width * (b - a).max(0.0),
            )
        };

        let (from, to) = (self.from, self.to);
        let value = self.value.clamp(from, to);
        let position = self.fraction(value);
        let warning = self.warning_from.map(|point| self.fraction(point));
        let step = self.step.unwrap_or((to - from) / 10.0);
        let on_moved = self.on_moved.clone();
        // What the wheel has not yet made a whole unit of (`remainder` of `AudioLevel.qml`).
        let kept = use_hook(|| Rc::new(RefCell::new(WheelRemainder::default())));
        let wheel = self.wheel;
        let wheel_moved = on_moved.clone();

        let percent_at = move |x: f32| -> f64 {
            // The pointer's x in the row, to a fraction of the track between the handle's centres.
            let f = ((x - handle / 2.0) / track_width).clamp(0.0, 1.0);
            let f = if rtl { 1.0 - f } else { f };
            from + f64::from(f) * (to - from)
        };
        let capture = use_capture({
            let on_moved = on_moved.clone();
            let on_hold = self.on_hold.clone();
            let hold = move |held: bool| {
                if let Some(on_hold) = &on_hold {
                    on_hold.call(held);
                }
            };
            move |event: CaptureEvent| match event.phase {
                Phase::Start => {
                    a11y_id.request_focus();
                    pressing.set(true);
                    hold(true);
                    on_moved.call(percent_at(event.local.0));
                }
                Phase::Move => on_moved.call(percent_at(event.local.0)),
                Phase::End => {
                    on_moved.call(percent_at(event.local.0));
                    pressing.set_if_modified(false);
                    hold(false);
                }
                Phase::Cancel => {
                    pressing.set_if_modified(false);
                    hold(false);
                }
            }
        });
        let tracker = capture.clone();

        // Motion (`SeekSlider.qml`): the track thickens, the preview fades and the thumb
        // scales over `Theme.motion` along out cubic; the fill's colour and the preview's
        // opacity name no easing, so they run linear.
        let quick = DeskMotion::Quick.duration(&tokens);
        let track_height = use_tween_curve(
            if interacting {
                Dim::SliderTrackActive.px()
            } else {
                Dim::SliderTrack.px()
            },
            quick,
            Curve::OutCubic,
        );
        let preview_shown = enabled && (hovering() || pressing());
        let preview_opacity = use_tween_curve(
            if preview_shown && !pressing() {
                PREVIEW_OPACITY
            } else {
                0.0
            },
            quick,
            Curve::Linear,
        );
        let active = use_tween_curve(if interacting { 1.0 } else { 0.0 }, quick, Curve::Linear);
        let thumb_scale = use_tween_curve(
            if pressing() {
                THUMB_PRESSED
            } else if interacting {
                THUMB_ACTIVE
            } else {
                1.0
            },
            quick,
            Curve::OutCubic,
        );

        let preview = if pressing() {
            position
        } else {
            ((hover_x() - handle / 2.0) / track_width).clamp(0.0, 1.0)
        };
        let preview = if rtl && !pressing() {
            1.0 - preview
        } else {
            preview
        };

        let accent = self
            .accent_colour
            .unwrap_or_else(|| self.accent.color(&tokens));
        let text = DeskPaint::Text.color(&tokens);
        let fill_colour = if self.muted || !enabled {
            DeskPaint::Muted.color(&tokens)
        } else {
            over(accent.with_af32(active), text)
        };
        let warning_colour = DeskPaint::SliderWarning.color(&tokens);

        let at = |left: f32, bar_width: f32, height: f32| {
            rect()
                .position(
                    Position::new_absolute()
                        .top(centre - height / 2.0)
                        .left(left),
                )
                .width(Size::px(bar_width))
                .height(Size::px(height))
        };
        let (track_left, track_span) = span(0.0, 1.0);
        let (fill_left, fill_span) = span(0.0, position);
        let (preview_left, preview_span) = span(0.0, preview);
        let ends = if rtl { Corners::Left } else { Corners::Right };
        let boost_limit = warning.filter(|limit| *limit < 1.0);
        rect()
            .component("SeekSlider")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Slider)
            .maybe(self.label.is_some(), |element| {
                element.a11y_alt(self.label.clone().unwrap_or_default())
            })
            .a11y_builder(move |builder| {
                builder.set_numeric_value(value);
                builder.set_min_numeric_value(from);
                builder.set_max_numeric_value(to);
                builder.set_orientation(accesskit::Orientation::Horizontal);
            })
            .tw(&tokens, &[h(Dim::Control)])
            .maybe(self.width.is_some(), |element| {
                element.tw(&tokens, &[w(self.width.unwrap_or(Dim::Field))])
            })
            .maybe(self.width.is_none(), |element| {
                element.tw(&tokens, &[w_full()])
            })
            .on_sized(move |event: Event<SizedEventData>| {
                if size.peek().size != event.area.size {
                    size.set(event.area);
                }
                tracker.sized(&event);
            })
            .maybe(enabled, |element| {
                capture
                    .handlers(element)
                    .cursor(CursorIcon::Pointer)
                    .on_pointer_enter(move |_| hovering.set(true))
                    .on_pointer_leave(move |_| hovering.set(false))
                    .maybe(wheel.is_some(), |element| {
                        element.on_wheel(move |event: Event<WheelEventData>| {
                            let Some((step, size)) = wheel else {
                                return;
                            };
                            if event.phase.is_end() {
                                return;
                            }
                            event.stop_propagation();
                            // A held handle is the pointer's (`enabled: ... && !gain.pressed`).
                            if pressing() {
                                kept.borrow_mut().clear();
                                return;
                            }
                            let units = step.units(event.source, event.delta_y);
                            let whole = kept.borrow_mut().take(&step, units);
                            if whole != 0.0 {
                                wheel_moved.call((value + whole * size).clamp(from, to));
                            }
                        })
                    })
                    .on_pointer_move(move |event: Event<PointerEventData>| {
                        hover_x.set_if_modified(event.element_location().x as f32);
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        let along = f64::from(direction.along(&event.key).unwrap_or(0));
                        let target = match event.key {
                            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                                value + step * along
                            }
                            Key::Named(NamedKey::ArrowUp) => value + step,
                            Key::Named(NamedKey::ArrowDown) => value - step,
                            Key::Named(NamedKey::Home) => from,
                            Key::Named(NamedKey::End) => to,
                            _ => return,
                        };
                        event.stop_propagation();
                        on_moved.call(target.clamp(from, to));
                    })
            })
            // The track (`SeekSlider.qml:50-54`), then the faint preview of the value under the
            // pointer, and beyond the limit the preview's warning part.
            .child(
                at(track_left, track_span, track_height)
                    .opacity(if enabled { 1.0 } else { DISABLED })
                    .tw(
                        &tokens,
                        &[rounded(Radius::Pill), bg(paint(DeskPaint::Outline))],
                    ),
            )
            .child(
                at(preview_left, preview_span, track_height)
                    .opacity(preview_opacity)
                    .tw(
                        &tokens,
                        &[rounded(Radius::Pill), bg(paint(DeskPaint::Muted))],
                    ),
            )
            .maybe_child(boost_limit.map(|limit| {
                let (left, boost) = span(limit, preview.max(limit));
                at(left, boost, track_height).opacity(preview_opacity).tw(
                    &tokens,
                    &[
                        rounded_on(Radius::Pill, ends, 0.0),
                        bg(paint(DeskPaint::SliderWarning)),
                    ],
                )
            }))
            // The fill, the boost past the limit and the limit's marker.
            .child(
                at(fill_left, fill_span, track_height)
                    .opacity(if enabled { 1.0 } else { DISABLED })
                    .tw(&tokens, &[rounded(Radius::Pill), fill(fill_colour)]),
            )
            .maybe_child(
                boost_limit
                    .filter(|limit| enabled && !self.muted && position > *limit)
                    .map(|limit| {
                        let (left, boost) = span(limit, position);
                        at(left, boost, track_height).tw(
                            &tokens,
                            &[rounded_on(Radius::Pill, ends, 0.0), fill(warning_colour)],
                        )
                    }),
            )
            .maybe_child(
                warning
                    .filter(|limit| *limit > 0.0 && *limit < 1.0)
                    .map(|limit| {
                        let (left, _) = span(limit, limit);
                        at(
                            left - MARKER_WIDTH / 2.0,
                            MARKER_WIDTH,
                            (track_height - 2.0).max(2.0),
                        )
                        .opacity(MARKER_OPACITY)
                        .tw(
                            &tokens,
                            &[rounded(Radius::Pill), bg(paint(DeskPaint::Background))],
                        )
                    }),
            )
            // The handle: a 20 px box whose position never changes with the pointer, holding
            // the focus line and the thumb, which alone scales (`SeekSlider.qml:131-165`).
            .child({
                let handle_left = if rtl {
                    track_width * (1.0 - position)
                } else {
                    track_width * position
                };
                let inner = rect()
                    .width(Size::px(handle))
                    .height(Size::px(handle))
                    .tw(&tokens, &[center(), rounded(Radius::Pill)])
                    .child(
                        rect()
                            .tw(&tokens, &[w(Dim::SliderThumb), h(Dim::SliderThumb)])
                            .scale(thumb_scale)
                            .opacity(if enabled { 1.0 } else { DISABLED })
                            .tw(
                                &tokens,
                                &[
                                    rounded(Radius::Pill),
                                    bg(paint(DeskPaint::Text)),
                                    border(Line::Edge(paint(DeskPaint::Elevated))),
                                ],
                            ),
                    );
                // The ring is the app's, outside the 20 px handle: the row is 36 px tall.
                inner.focusable(focus()).position(
                    Position::new_absolute()
                        .top(centre - handle / 2.0)
                        .left(handle_left),
                )
            })
    }
}

/// A slider of the lock screen and of installer cards (`SessionSlider.qml`): a translucent
/// 4 px track, a fill and a 16 px round handle, with a caption on the left and the value on
/// the right above it. It is the same slider on glass as on a card: `fill` colours the fill
/// and the handle (white on the lock screen, the accent where it is a setting).
pub fn session_slider(value: f64, on_moved: impl Into<EventHandler<f64>>) -> SessionSlider {
    SessionSlider {
        value,
        from: 0.0,
        to: 1.0,
        step: None,
        caption: String::new(),
        value_text: String::new(),
        fill: Paint::Knob,
        unit: 1.0,
        enabled: true,
        on_moved: on_moved.into(),
    }
}

/// See [`session_slider`].
#[derive(PartialEq)]
pub struct SessionSlider {
    value: f64,
    from: f64,
    to: f64,
    step: Option<f64>,
    caption: String,
    value_text: String,
    fill: Paint,
    unit: f32,
    enabled: bool,
    on_moved: EventHandler<f64>,
}

impl SessionSlider {
    pub fn range(mut self, from: f64, to: f64) -> Self {
        self.from = from;
        self.to = to.max(from);
        self
    }

    /// How far an arrow key moves the value; a twentieth of the range by default.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// The label above the track on the left, and the value on the right.
    pub fn labels(mut self, caption: impl Into<String>, value_text: impl Into<String>) -> Self {
        self.caption = caption.into();
        self.value_text = value_text.into();
        self
    }

    /// The colour of the fill and the handle: white by default.
    pub fn fill(mut self, fill: Paint) -> Self {
        self.fill = fill;
        self
    }

    /// Scales the labels for a surface that scales its type (the installer).
    pub fn unit(mut self, unit: f32) -> Self {
        self.unit = unit;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// The label type of the lock screen's slider: 15 px (`SessionSlider.qml:72`) on the desktop's
/// 14 px body, scaled.
const SESSION_LABEL_SCALE: f32 = 15.0 / 14.0;

impl Component for SessionSlider {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut size = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let enabled = use_enabled(self.enabled);
        let handle = Dim::SliderThumb.px();
        let measured = size.read().width();
        let width = if measured > handle {
            measured
        } else {
            Dim::Field.px()
        };
        let travel = (width - handle).max(1.0);
        let (from, to) = (self.from, self.to);
        let value = self.value.clamp(from, to);
        let fraction = if to > from {
            ((value - from) / (to - from)) as f32
        } else {
            0.0
        };
        let step = self.step.unwrap_or((to - from) / 20.0);
        let on_moved = self.on_moved.clone();
        let percent_at = move |x: f32| -> f64 {
            from + f64::from(((x - handle / 2.0) / travel).clamp(0.0, 1.0)) * (to - from)
        };
        let capture = use_capture({
            let on_moved = on_moved.clone();
            move |event: CaptureEvent| {
                if matches!(event.phase, Phase::Start) {
                    a11y_id.request_focus();
                }
                if !matches!(event.phase, Phase::Cancel) {
                    on_moved.call(percent_at(event.local.0));
                }
            }
        });
        let tracker = capture.clone();
        let has_labels = !self.caption.is_empty() || !self.value_text.is_empty();
        let scale = self.unit * SESSION_LABEL_SCALE;
        let fill_paint = if enabled {
            self.fill
        } else {
            paint(DeskPaint::Muted)
        };
        let handle_x = (fraction * travel).round();
        let labels = rect()
            .tw(
                &tokens,
                &[w_full(), flex_row(), justify(Align::Between), pb(S1)],
            )
            .child(
                TextStyle {
                    ink: crate::typography::Ink::Desk(DeskPaint::Muted),
                    ..DESK_TEXT
                }
                .label_scaled(&tokens, self.caption.clone(), scale)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
            )
            .child(
                DESK_TEXT
                    .label_scaled(&tokens, self.value_text.clone(), scale)
                    .max_lines(1),
            );
        rect()
            .component("SessionSlider")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_alt(self.caption.clone())
            .a11y_builder(move |builder| {
                builder.set_numeric_value(value);
                builder.set_min_numeric_value(from);
                builder.set_max_numeric_value(to);
            })
            .tw(&tokens, &[w_full(), flex_col()])
            .on_sized(move |event: Event<SizedEventData>| {
                if size.peek().size != event.area.size {
                    size.set(event.area);
                }
                tracker.sized(&event);
            })
            .maybe(enabled, |element| {
                capture
                    .handlers(element)
                    .cursor(CursorIcon::Pointer)
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        let big = step.max((to - from) / 10.0);
                        let target = match event.key {
                            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowDown) => value - step,
                            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowUp) => value + step,
                            Key::Named(NamedKey::PageDown) => value - big,
                            Key::Named(NamedKey::PageUp) => value + big,
                            Key::Named(NamedKey::Home) => from,
                            Key::Named(NamedKey::End) => to,
                            _ => return,
                        };
                        event.stop_propagation();
                        on_moved.call(target.clamp(from, to));
                    })
            })
            .maybe_child(has_labels.then_some(labels))
            .child(
                rect()
                    .tw(&tokens, &[w_full(), h(Dim::Box5), items(Align::Center)])
                    // The track, 4 px, white at 22 %: `Qt.rgba(1, 1, 1, 0.22)`.
                    .child(
                        rect()
                            .tw(
                                &tokens,
                                &[
                                    w_full(),
                                    h(Dim::Box1),
                                    rounded(Radius::Pill),
                                    bg(Paint::Track),
                                ],
                            )
                            .child(
                                rect()
                                    // ui-lint: allow(a fill measured at run time from the value)
                                    .width(Size::px(handle_x + handle / 2.0))
                                    .tw(
                                        &tokens,
                                        &[h_full(), rounded(Radius::Pill), bg(fill_paint)],
                                    ),
                            ),
                    )
                    .child(
                        rect()
                            .width(Size::px(handle))
                            .height(Size::px(handle))
                            .tw(
                                &tokens,
                                &[
                                    rounded(Radius::Pill),
                                    bg(fill_paint),
                                    border(Line::Hairline),
                                ],
                            )
                            .focusable(focus())
                            .position(
                                Position::new_absolute()
                                    .top((Dim::Box5.px() - handle) / 2.0)
                                    .left(handle_x),
                            ),
                    ),
            )
    }
}
