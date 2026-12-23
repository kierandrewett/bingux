//! The login screen's pieces, beside the lock's ([`super::session`]): the frosted button of the corners, the network mark, the
//! switch-user handle and the swipe area behind it, the startup progress, the list of accounts, the power panel and, putting
//! them together, [`greeter_screen`] (`auth/AuthButton.qml`, `auth/AuthProgress.qml`, `auth/AccountPicker.qml`,
//! `greeter/BsmPowerMenu.qml`, `greeter/BsmNetworkIndicator.qml` and the screen of `greeter/BsmGreeterScreen.qml`).
//!
//! Like the lock's, these are views. The program that hosts the screen knows the accounts, the conversation and the launch;
//! it passes what is shown as plain data and hears what the person does as one [`GreeterEvent`]. A typed answer is never in
//! the tree: the field shows [`FieldText`](super::FieldText), a count of dots, and the program keeps the text.
//!
//! The panels (the account list, the power panel) are drawn inside the screen's own surface, because a program that is a
//! layer surface has no popup the compositor composes.

use std::path::PathBuf;

use freya::animation::*;
use freya::prelude::*;

use super::session::{
    FIELD_BLUR, FIELD_SATURATION, FieldBackdrop, ScreenView, SessionScreen, session_avatar,
    session_look, session_screen, use_backdrop, use_screen_size, use_session_palette,
};
use super::symbolic::symbolic_icon;
use crate::component::ComponentName;
use crate::controls::path_label::text_width;
use crate::controls::press::use_press;
use crate::motion::{use_cycle_while, use_tween_eased, use_tween_with};
use crate::style::desktop::{
    CLEAR, DESK_SMALL, SessionLook, WEIGHT_MEDIUM, WEIGHT_NORMAL, WEIGHT_SEMI_BOLD, black, clipped,
    clipped_round, filled_round, outlined_frame, panel_tint, sheet_tint, white,
};
use crate::style::*;
use crate::surface::{is_activation_key, use_tokens};
use crate::typography::{Ink, Leading, TextStyle};

fn label_style(size: TextSize, weight: FontWeight) -> TextStyle {
    TextStyle {
        size,
        weight,
        ink: Ink::Desk(DeskPaint::Text),
        leading: Leading::NATURAL,
        tracking: 0.0,
        tabular: false,
        mono: false,
    }
}

// ---- Glass ---------------------------------------------------------------------------------------------------------------

/// A frosted surface (`SessionGlass.qml`): the picture behind the screen blurred and a little more saturated under a tint with a
/// 1 px outline, round by `radius`. The flat look has the tint alone. It is as large as its child, and finds out where it is
/// so that the picture lies where the screen draws it.
#[derive(PartialEq)]
struct Glass {
    radius: f32,
    tint: Color,
    outline: Color,
    child: Element,
}

fn glass(radius: f32, tint: Color, outline: Color, child: impl Into<Element>) -> Glass {
    Glass {
        radius,
        tint,
        outline,
        child: child.into(),
    }
}

impl Component for Glass {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let backdrop = use_backdrop().filter(|_| !tokens.reduce_transparency);
        let mut at = use_state(|| (0.0_f32, 0.0_f32));
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        let (width, height) = size();
        let blurred = backdrop.map(|backdrop: FieldBackdrop| {
            let (x, y) = at();
            clipped_round(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height)),
                self.radius,
            )
            .child(
                rect()
                    .position(Position::new_absolute().top(-y).left(-x))
                    .width(Size::px(backdrop.screen.0))
                    .height(Size::px(backdrop.screen.1))
                    .child(
                        ImageViewer::new(backdrop.picture.clone())
                            .width(Size::fill())
                            .height(Size::fill())
                            .aspect_ratio(AspectRatio::Max)
                            .image_cover(ImageCover::Center)
                            .blur(FIELD_BLUR)
                            .saturation(FIELD_SATURATION),
                    ),
            )
        });
        let surface = outlined_frame(
            rect()
                .position(Position::new_absolute().top(0.0).left(0.0))
                .width(Size::px(width))
                .height(Size::px(height))
                .tw(&tokens, &[fill(self.tint)]),
            self.radius,
            self.outline,
            None,
        );
        rect()
            .on_sized(move |event: Event<SizedEventData>| {
                at.set_if_modified((event.area.min_x(), event.area.min_y()));
                size.set_if_modified((event.area.width(), event.area.height()));
            })
            .maybe_child(blurred)
            .child(surface)
            .child(self.child.clone())
    }
}

// ---- The button ----------------------------------------------------------------------------------------------------------

const BUTTON_HEIGHT: f32 = 32.0;
const BUTTON_PAD: f32 = 16.0;
const BUTTON_GAP: f32 = 6.0;

/// A frosted pill button of the login screen (`AuthButton.qml`): 32 px high, 16 px of room each side of an optional 16 px icon
/// and a 13 px label, lighter under the pointer and the keyboard focus (which also draws the focus outline), lightest while
/// pressed, `primary` a little lighter at rest. A button with an icon and no text is 48 px wide.
pub fn session_button(
    text: impl Into<String>,
    on_press: impl Into<EventHandler<()>>,
) -> SessionButton {
    SessionButton {
        text: text.into(),
        icon: None,
        primary: false,
        enabled: true,
        name: None,
        on_press: on_press.into(),
    }
}

/// See [`session_button`].
#[derive(PartialEq)]
pub struct SessionButton {
    text: String,
    icon: Option<String>,
    primary: bool,
    enabled: bool,
    name: Option<String>,
    on_press: EventHandler<()>,
}

impl SessionButton {
    /// The icon before the label, by name (`BinguxIcons`).
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Fills the button a little more at rest and sets its label in semibold: the action the screen wants.
    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    /// A disabled button is drawn at half strength and takes no press.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The name assistive technology reads, for a button that has no text ("Power options").
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
}

impl Component for SessionButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let enabled = self.enabled;
        let ring = focus() == Focus::Keyboard;
        let tint = if pressing() {
            white(0.34)
        } else if hovering() || ring {
            white(0.26)
        } else if self.primary {
            white(0.22)
        } else {
            palette.glass
        };
        let outline = if ring {
            palette.glass_outline_focus
        } else {
            palette.glass_outline
        };
        let style = label_style(
            TextSize::Sm,
            if self.primary {
                WEIGHT_SEMI_BOLD
            } else {
                WEIGHT_NORMAL
            },
        );
        let text_room = if self.text.is_empty() {
            0.0
        } else {
            text_width(&self.text, style)
        };
        let icon_room = if self.icon.is_some() { 16.0 } else { 0.0 };
        let between = if self.icon.is_some() && !self.text.is_empty() {
            BUTTON_GAP
        } else {
            0.0
        };
        let width = icon_room + between + text_room + BUTTON_PAD * 2.0;
        let content = rect()
            .width(Size::px(width))
            .height(Size::px(BUTTON_HEIGHT))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    center(),
                    gap(Space::new(BUTTON_GAP, BUTTON_GAP)),
                ],
            )
            .maybe_child(self.icon.clone().map(|icon| {
                symbolic_icon(icon)
                    .size(IconSize::Control)
                    .colour(palette.ink)
            }))
            .maybe_child((!self.text.is_empty()).then(|| {
                style
                    .label_filled(&tokens, self.text.clone(), palette.ink)
                    .max_lines(1)
            }));
        rect()
            .component("SessionButton")
            .width(Size::px(width))
            .height(Size::px(BUTTON_HEIGHT))
            .opacity(if enabled { 1.0 } else { 0.5 })
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.name.clone().unwrap_or_else(|| self.text.clone()))
            .child(glass(BUTTON_HEIGHT / 2.0, tint, outline, content))
            .maybe(enabled, |button| {
                button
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
                    .on_global_pointer_move(move |event: Event<PointerEventData>| {
                        press.moved(&event)
                    })
                    .on_global_pointer_up(move |_| {
                        press.release();
                        pressing.set_if_modified(false);
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if press.tap(&event) {
                            on_press.call(());
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            key_press.call(());
                        }
                    })
            })
    }
}

// ---- The network mark ----------------------------------------------------------------------------------------------------

/// What the network mark says (`BsmNetworkIndicator.qml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkState {
    /// A wired connection is up.
    Wired,
    /// A Wi-Fi connection is up and there is no wired one.
    Wifi,
    /// Neither.
    Offline,
}

impl NetworkState {
    fn icon(self) -> &'static str {
        match self {
            Self::Wired => "network-wired-symbolic",
            Self::Wifi => "network-wireless-symbolic",
            Self::Offline => "network-offline-symbolic",
        }
    }

    fn description(self) -> String {
        match self {
            Self::Wired => crate::tr!("ui-greeter-network-wired"),
            Self::Wifi => crate::tr!("ui-greeter-network-wifi"),
            Self::Offline => crate::tr!("ui-greeter-network-offline"),
        }
    }
}

/// The read-only network mark of the corner: a 32 px frosted pill with a 16 px icon. The greeter cannot join networks; it says
/// whether there is one.
pub fn session_network_pill(state: NetworkState) -> SessionNetworkPill {
    SessionNetworkPill { state }
}

/// See [`session_network_pill`].
#[derive(Clone, Copy, PartialEq)]
pub struct SessionNetworkPill {
    state: NetworkState,
}

impl Component for SessionNetworkPill {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let face = rect()
            .width(Size::px(BUTTON_HEIGHT))
            .height(Size::px(BUTTON_HEIGHT))
            .tw(&tokens, &[center()])
            .child(
                symbolic_icon(self.state.icon())
                    .size(IconSize::Control)
                    .colour(palette.ink),
            );
        rect()
            .component("SessionNetworkPill")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(self.state.description())
            .child(glass(
                BUTTON_HEIGHT / 2.0,
                palette.glass,
                palette.glass_outline,
                face,
            ))
    }
}

// ---- The handle and the swipe area ----------------------------------------------------------------------------------------

/// The height of the handle of the locked screen.
const HANDLE_HEIGHT: f32 = 30.0;
/// The height of the area along the bottom edge that takes a swipe (`BsmGreeterScreen.qml:176-250`).
const SWIPE_AREA: f32 = 96.0;
/// How far up a swipe must go to open the list.
pub const SWIPE_OPEN: f32 = 48.0;

/// The area along the bottom edge of the locked screen that opens the list of accounts, and the handle in its middle that
/// says so: a drag upwards more than 48 px calls `on_swipe` with how far it went (negative is up) and the handle opens the
/// list at a press or Return. The area covers nothing but its own strip; it sits under the corner rows, so a press on a corner
/// button reaches the button.
pub fn session_gesture(
    on_swipe: impl Into<EventHandler<f32>>,
    on_open: impl Into<EventHandler<()>>,
) -> SessionGesture {
    SessionGesture {
        on_swipe: on_swipe.into(),
        on_open: on_open.into(),
    }
}

/// See [`session_gesture`].
#[derive(PartialEq)]
pub struct SessionGesture {
    on_swipe: EventHandler<f32>,
    on_open: EventHandler<()>,
}

impl Component for SessionGesture {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // Where a drag began on the strip, and how far it has gone since.
        let mut origin = use_state(|| None::<f32>);
        let mut travelled = use_state(|| 0.0_f32);
        let on_swipe = self.on_swipe.clone();
        rect()
            .component("SessionGesture")
            .width(Size::fill())
            .height(Size::px(SWIPE_AREA))
            .on_pointer_down(move |event: Event<PointerEventData>| {
                origin.set(Some(event.global_location().y as f32));
                travelled.set(0.0);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| {
                if let Some(start) = origin() {
                    travelled.set(event.global_location().y as f32 - start);
                }
            })
            .on_global_pointer_up(move |_| {
                if origin().take().is_some() {
                    on_swipe.call(travelled());
                }
                origin.set(None);
            })
            .child(
                rect()
                    .position(Position::new_absolute().bottom(8.0).left(0.0))
                    .width(Size::fill())
                    .tw(&tokens, &[flex_row(), justify(Align::Center)])
                    .child(session_handle(self.on_open.clone())),
            )
    }
}

/// The handle of the locked screen: "Switch user" with an up chevron, 30 px high, quiet (0.62) until the pointer or the
/// keyboard is on it (`BsmGreeterScreen.qml:203-247`).
fn session_handle(on_press: EventHandler<()>) -> SessionHandle {
    SessionHandle { on_press }
}

#[derive(PartialEq)]
struct SessionHandle {
    on_press: EventHandler<()>,
}

impl Component for SessionHandle {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let ring = focus() == Focus::Keyboard;
        let lit = hovering() || ring;
        let quick = DeskMotion::Quick.duration(&tokens);
        let opacity = use_tween_with(0.62, if lit { 1.0 } else { 0.62 }, quick, Function::Linear);
        let style = label_style(TextSize::Dense, WEIGHT_NORMAL);
        let text = crate::tr!("ui-greeter-switch-user");
        let width = 12.0 + 6.0 + text_width(&text, style) + 24.0;
        let face = filled_round(
            rect()
                .width(Size::px(width))
                .height(Size::px(HANDLE_HEIGHT))
                .tw(&tokens, &[flex_row(), center(), gap(Space::new(6.0, 6.0))]),
            HANDLE_HEIGHT / 2.0,
            if pressing() {
                white(0.3)
            } else if lit {
                white(0.18)
            } else {
                CLEAR
            },
        )
        .child(
            symbolic_icon("pan-up-symbolic")
                .size(IconSize::Mark)
                .colour(palette.ink),
        )
        .child(
            style
                .label_filled(&tokens, text.clone(), palette.ink)
                .max_lines(1),
        );
        let face = if ring {
            outlined_frame(face, HANDLE_HEIGHT / 2.0, white(0.5), None)
        } else {
            face
        };
        face.component("SessionHandle")
            .opacity(opacity)
            .a11y_id(a11y_id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(text)
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                // The press is the handle's, not the swipe area's: a drag that begins on it is not a swipe.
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
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if is_activation_key(&event.key) {
                    event.stop_propagation();
                    key_press.call(());
                }
            })
    }
}

// ---- Startup progress ----------------------------------------------------------------------------------------------------

/// What the startup progress block shows (`AuthProgress.qml`): the model of the launch, already put into words.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgressView {
    /// The stage in progress, or the failure's title.
    pub label: String,
    /// "1 of 2" while a counted stage reports its counts, else empty.
    pub count: String,
    /// The weighted fraction, 0 to 100.
    pub percent: u32,
    /// The pending stage has no counts: the fill holds still and a pulse at its edge says that work goes on.
    pub indeterminate: bool,
    /// The launch failed: the bar and the title turn to the danger ink.
    pub failed: bool,
    /// What the backend said about the failure, when it adds words to the title.
    pub detail: Option<String>,
    /// Shows the failure's actions (this output takes input).
    pub actions: bool,
}

/// What a person chose in the failure row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressAction {
    /// Retry the launch.
    Retry,
    /// Leave the launch for the list of accounts.
    Back,
    /// Open the power panel.
    Power,
}

/// The startup progress block (`AuthProgress.qml`): the stage and its count over a 6 px track whose fill follows the model
/// and eases to each new value in 280 ms, a pulse at the fill's edge while no count is known, and, after a failure, the
/// detail and the buttons Retry, Back to accounts and Power.
pub fn session_progress(
    view: ProgressView,
    on_action: impl Into<EventHandler<ProgressAction>>,
) -> SessionProgress {
    SessionProgress {
        view,
        on_action: on_action.into(),
    }
}

/// See [`session_progress`].
#[derive(PartialEq)]
pub struct SessionProgress {
    view: ProgressView,
    on_action: EventHandler<ProgressAction>,
}

/// The opacity of the activity pulse at `phase` of its loop (0 to 1): from 1 to 0.25 and back to 1, each way 700 ms along
/// `InOutSine` (`AuthProgress.qml:130-143`).
pub fn pulse_level(phase: f32) -> f32 {
    let phase = phase.rem_euclid(1.0);
    let in_out = |t: f32| (1.0 - (std::f32::consts::PI * t).cos()) / 2.0;
    if phase < 0.5 {
        1.0 - 0.75 * in_out(phase * 2.0)
    } else {
        0.25 + 0.75 * in_out((phase - 0.5) * 2.0)
    }
}

/// The track's height and the pulse's width (`AuthProgress.qml:80, 111`).
const TRACK: f32 = 6.0;
const PULSE: f32 = 48.0;

impl Component for SessionProgress {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let view = &self.view;
        let mut track_width = use_state(|| 0.0_f32);
        let fraction = view.percent.min(100) as f32 / 100.0;
        let ease = DeskMotion::SessionProgress.duration(&tokens);
        // The fill eases between values the model confirmed; nothing here moves it on a timer.
        let value = use_tween_with(fraction, fraction, ease, Function::Cubic);
        let running = view.indeterminate && !tokens.reduced_motion;
        let phase = use_cycle_while(1400, running);
        let pulse = if running { pulse_level(phase) } else { 1.0 };

        let width = track_width();
        let fill_width = if view.percent > 0 {
            (width * value).max(TRACK)
        } else {
            (width * value).max(0.0)
        };
        let ink = if view.failed {
            palette.danger
        } else {
            palette.ink
        };
        let span = PULSE.min(width);
        let pulse_x = (fill_width.min(width - span)).max(0.0);

        let title = label_style(TextSize::Sm, WEIGHT_SEMI_BOLD)
            .label_filled(&tokens, view.label.clone(), ink)
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
            .width(Size::fill());
        let count = (!view.count.is_empty()).then(|| {
            DESK_SMALL
                .label_filled(&tokens, view.count.clone(), palette.ink_muted)
                .max_lines(1)
        });
        let heading = rect()
            .width(Size::fill())
            .tw(&tokens, &[flex_row(), items(Align::Center), gap(S2)])
            .child(title)
            .maybe_child(count);

        let track = rect()
            .width(Size::fill())
            .height(Size::px(TRACK))
            .on_sized(move |event: Event<SizedEventData>| {
                track_width.set_if_modified(event.area.width());
            })
            .child(filled_round(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::px(TRACK)),
                TRACK / 2.0,
                palette.track,
            ))
            .child(filled_round(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(fill_width))
                    .height(Size::px(TRACK)),
                TRACK / 2.0,
                ink,
            ))
            .maybe_child(view.indeterminate.then(|| {
                gradient_fill(
                    filled_round(
                        rect()
                            .position(Position::new_absolute().top(0.0).left(pulse_x))
                            .width(Size::px(span))
                            .height(Size::px(TRACK)),
                        TRACK / 2.0,
                        CLEAR,
                    )
                    .opacity(pulse),
                    LinearGradient::new()
                        .angle(90.0)
                        .stop(GradientStop::new(palette.ink.with_af32(0.55), 0.0))
                        .stop(GradientStop::new(palette.ink.with_af32(0.0), 100.0)),
                )
            }));

        let detail = view.detail.clone().map(|text| {
            DESK_SMALL
                .paragraph_filled(&tokens, text, palette.ink_muted)
                .text_align(TextAlign::Center)
                .width(Size::fill())
        });

        let on_action = self.on_action.clone();
        let actions = (view.failed && view.actions).then(|| {
            let retry = on_action.clone();
            let back = on_action.clone();
            let power = on_action.clone();
            rect()
                .tw(&tokens, &[flex_row(), center(), gap(S2), mt(S1)])
                .child(
                    session_button(crate::tr!("ui-greeter-retry"), move |()| {
                        retry.call(ProgressAction::Retry)
                    })
                    .primary(true),
                )
                .child(session_button(
                    crate::tr!("ui-greeter-back-to-accounts"),
                    move |()| back.call(ProgressAction::Back),
                ))
                .child(
                    session_button("", move |()| power.call(ProgressAction::Power))
                        .icon("system-shutdown-symbolic")
                        .name(crate::tr!("ui-greeter-power-options")),
                )
        });

        rect()
            .component("SessionProgress")
            .width(Size::fill())
            .tw(&tokens, &[flex_col(), gap(S2)])
            .a11y_role(AccessibilityRole::ProgressIndicator)
            .a11y_alt(view.label.clone())
            .a11y_builder({
                let description = match (&view.detail, view.failed) {
                    (Some(detail), true) => detail.clone(),
                    _ => format!("{} percent", view.percent),
                };
                move |node| node.set_description(description)
            })
            .child(heading)
            .child(track)
            .maybe_child(detail)
            .maybe_child(actions)
    }
}

// ---- The list of accounts ----------------------------------------------------------------------------------------------

/// One account of the list (`AccountPicker.qml:152-231`).
#[derive(Clone, Debug, PartialEq)]
pub struct AccountRow {
    /// The account's id, passed back when the row is chosen.
    pub uid: u32,
    /// The name of the row.
    pub name: String,
    /// The account's picture; the monogram without one.
    pub picture: Option<PathBuf>,
    /// What the account's session is doing, in words ("Running, locked").
    pub status: String,
    /// A session is running: a green dot before the status.
    pub running: bool,
    /// The row can be chosen. A row that cannot is drawn at half strength and does nothing.
    pub selectable: bool,
    /// The account the screen shows now: a tick and a quiet fill.
    pub selected: bool,
}

/// What the list shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetView {
    /// Whether it is up. It slides in from the bottom edge over 420 ms and out again.
    pub open: bool,
    /// The accounts, in order.
    pub rows: Vec<AccountRow>,
}

/// What a person did in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetEvent {
    /// A row was chosen.
    Choose(u32),
    /// The list was dismissed: Escape, a press outside it, or the handle dragged down.
    Dismiss,
}

/// The sheet's rows are 60 px, its handle 24 px (`AccountPicker.qml:75, 91`).
const SHEET_ROW: f32 = 60.0;
const SHEET_HANDLE: f32 = 24.0;
/// The room around the list inside the sheet.
const SHEET_PAD: f32 = 8.0;
/// The dot before the status of a row whose session runs.
const RUNNING_DOT: f32 = 7.0;
/// The bar drawn in the handle.
const HANDLE_BAR_WIDTH: f32 = 36.0;
const HANDLE_BAR_HEIGHT: f32 = 4.0;
/// A drag of the handle this far down closes the sheet (`AccountPicker.qml:116`).
pub const SHEET_CLOSE_DRAG: f32 = 64.0;

/// The accounts, sliding up from the bottom edge (`AccountPicker.qml`): a frosted sheet with a handle, a row for each account
/// with its picture, its name and the state of its session, a scrim over the rest of the screen that a press dismisses.
/// Up, Down, Home and End move the current row, Return, Enter and Space choose it, Escape closes the sheet; a drag of the
/// handle downwards closes it too.
pub fn account_sheet(
    view: SheetView,
    on_event: impl Into<EventHandler<SheetEvent>>,
) -> AccountSheet {
    AccountSheet {
        view,
        on_event: on_event.into(),
    }
}

/// See [`account_sheet`].
#[derive(PartialEq)]
pub struct AccountSheet {
    view: SheetView,
    on_event: EventHandler<SheetEvent>,
}

impl Component for AccountSheet {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let view = &self.view;
        // Inside a screen the screen's size; alone (a demo, a test) the sheet's own box.
        let mut area = use_state(|| (0.0_f32, 0.0_f32));
        let screen = use_screen_size();
        let (width, height) = if screen.1 > 0.0 { screen } else { area() };
        let mut current = use_state(|| 0_usize);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut origin = use_state(|| None::<f32>);
        let mut travelled = use_state(|| 0.0_f32);
        let press = use_press();

        // The list opens on the account the screen shows, and takes the keyboard.
        let selected = view.rows.iter().position(|row| row.selected).unwrap_or(0);
        use_side_effect_with_deps(
            &(view.open, selected),
            move |&(open, selected): &(bool, usize)| {
                if open {
                    current.set(selected);
                    a11y_id.request_focus();
                }
            },
        );

        // The reveal runs out cubic as the sheet opens and in cubic as it closes; one tween for each, the one that is not
        // the direction in use following along unseen.
        let enter = DeskMotion::SessionEnter.duration(&tokens);
        let target = if view.open { 1.0 } else { 0.0 };
        let opening = use_tween_eased(0.0, target, enter, Function::Cubic, Ease::Out);
        let closing = use_tween_eased(0.0, target, enter, Function::Cubic, Ease::In);
        let reveal = if view.open { opening } else { closing };

        let count = view.rows.len();
        let margin = (height * 0.04).round().max(20.0);
        let sheet_width = (width - 40.0).min(440.0);
        let wanted = SHEET_HANDLE + count as f32 * SHEET_ROW + 16.0;
        let sheet_height = wanted.min((height * 0.62).round());
        let scrolls = wanted > sheet_height;
        let body_height = sheet_height - SHEET_HANDLE - SHEET_PAD;
        let body_width = sheet_width - 2.0 * SHEET_PAD;
        let x = ((width - sheet_width) / 2.0).round();
        let y = height - (sheet_height + margin) * reveal;

        let tint = sheet_tint(palette.dark_ink, tokens.reduce_transparency);

        let make_current = EventHandler::new(move |index: usize| current.clone().set(index));
        let rows: Vec<Element> = view
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                SheetRow {
                    row: row.clone(),
                    current: index == current() && focus().is_focused(),
                    index,
                    on_event: self.on_event.clone(),
                    on_current: make_current.clone(),
                    width: body_width,
                }
                .into_element()
            })
            .collect();
        let list = rect().width(Size::fill()).children(rows);
        let body: Element = if scrolls {
            ScrollView::new()
                .width(Size::fill())
                .height(Size::px(body_height))
                .show_scrollbar(false)
                .child(list)
                .into_element()
        } else {
            list.into_element()
        };

        let on_dismiss = self.on_event.clone();
        let on_key = self.on_event.clone();
        let handle_event = self.on_event.clone();
        let rows_snapshot: Vec<(u32, bool)> = view
            .rows
            .iter()
            .map(|row| (row.uid, row.selectable))
            .collect();
        let chooses = move |index: usize| {
            if let Some((uid, selectable)) = rows_snapshot.get(index)
                && *selectable
            {
                on_key.call(SheetEvent::Choose(*uid));
            }
        };

        let handle = rect()
            .width(Size::fill())
            .height(Size::px(SHEET_HANDLE))
            .tw(&tokens, &[center()])
            .on_pointer_down(move |event: Event<PointerEventData>| {
                origin.set(Some(event.global_location().y as f32));
                travelled.set(0.0);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| {
                if let Some(start) = origin() {
                    travelled.set(event.global_location().y as f32 - start);
                }
            })
            .on_global_pointer_up(move |_| {
                if origin().take().is_some() && travelled() > SHEET_CLOSE_DRAG {
                    handle_event.call(SheetEvent::Dismiss);
                }
                origin.set(None);
            })
            .child(
                filled_round(
                    rect()
                        .width(Size::px(HANDLE_BAR_WIDTH))
                        .height(Size::px(HANDLE_BAR_HEIGHT)),
                    HANDLE_BAR_HEIGHT / 2.0,
                    palette.ink_muted,
                )
                .opacity(0.6),
            );

        let sheet = rect()
            .position(Position::new_absolute().top(y).left(x))
            .width(Size::px(sheet_width))
            .height(Size::px(sheet_height))
            .opacity((reveal * 1.6).min(1.0))
            .a11y_id(a11y_id)
            .a11y_focusable(view.open)
            .a11y_role(AccessibilityRole::ListBox)
            .a11y_alt(crate::tr!("ui-greeter-accounts"))
            // A press inside the sheet is the sheet's: it never reaches the scrim under it.
            .on_pointer_down(move |event: Event<PointerEventData>| event.stop_propagation())
            .on_key_down(move |event: Event<KeyboardEventData>| {
                let last = count.saturating_sub(1);
                match &event.key {
                    Key::Named(NamedKey::ArrowUp) => current.set(current().saturating_sub(1)),
                    Key::Named(NamedKey::ArrowDown) => current.set((current() + 1).min(last)),
                    Key::Named(NamedKey::Home) => current.set(0),
                    Key::Named(NamedKey::End) => current.set(last),
                    Key::Named(NamedKey::Escape) => on_dismiss.call(SheetEvent::Dismiss),
                    key if is_activation_key(key) => chooses(current()),
                    _ => return,
                }
                event.stop_propagation();
            })
            .child(glass(
                20.0,
                tint,
                palette.glass_outline,
                rect()
                    .width(Size::px(sheet_width))
                    .height(Size::px(sheet_height))
                    .child(handle)
                    .child(
                        clipped(
                            rect()
                                .tw(
                                    &tokens,
                                    &[mx(Space::new(8.0, 8.0)), mb(Space::new(8.0, 8.0))],
                                )
                                .width(Size::px(body_width)),
                        )
                        .child(body),
                    ),
            ));

        let scrim = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .width(Size::px(width))
            .height(Size::px(height))
            .tw(&tokens, &[fill(black(0.32 * reveal))])
            .on_press({
                let on_event = self.on_event.clone();
                move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    on_event.call(SheetEvent::Dismiss);
                }
            });

        rect()
            .component("AccountSheet")
            .width(Size::fill())
            .height(Size::fill())
            .on_sized(move |event: Event<SizedEventData>| {
                area.set_if_modified((event.area.width(), event.area.height()));
            })
            .maybe_child((reveal > 0.0).then_some(scrim))
            .maybe_child((reveal > 0.0).then_some(sheet))
    }
}

/// One row of the list.
#[derive(PartialEq)]
struct SheetRow {
    row: AccountRow,
    /// The row is the current one of a list that has the keyboard.
    current: bool,
    index: usize,
    on_event: EventHandler<SheetEvent>,
    on_current: EventHandler<usize>,
    /// The row's width: the text of the selected row is as wide as what the avatar and the tick leave.
    width: f32,
}

impl Component for SheetRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let row = &self.row;
        let selectable = row.selectable;
        let on_event = self.on_event.clone();
        let uid = row.uid;
        let on_current = self.on_current.clone();
        let index = self.index;
        let fill_colour = if pressing() && selectable {
            white(0.26)
        } else if (hovering() && selectable) || self.current {
            white(0.16)
        } else if row.selected {
            white(0.10)
        } else {
            CLEAR
        };
        let name = label_style(TextSize::Md, WEIGHT_SEMI_BOLD)
            .label_filled(&tokens, row.name.clone(), palette.ink)
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
            .width(Size::fill());
        let state = rect()
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), gap(Space::new(6.0, 6.0))],
            )
            .maybe_child(row.running.then(|| {
                filled_round(
                    rect()
                        .width(Size::px(RUNNING_DOT))
                        .height(Size::px(RUNNING_DOT)),
                    RUNNING_DOT / 2.0,
                    DeskPaint::Success.color(&tokens),
                )
            }))
            .child(
                DESK_SMALL
                    .label_filled(&tokens, row.status.clone(), palette.ink_muted)
                    .max_lines(1),
            );
        // A flex share does not leave room for the tick that follows it (it lands past the row's edge), so the selected row's
        // text has the width that is left, worked out from the row's: padding, avatar, gap, gap, tick.
        let text_width = if row.selected {
            Size::px(self.width - 2.0 * 12.0 - 40.0 - 2.0 * 12.0 - IconSize::Text.px())
        } else {
            Size::flex(1.0)
        };
        let text = rect()
            // ui-lint: allow(the selected row's text takes what the avatar and the tick leave of a row of known width)
            .width(text_width)
            .tw(&tokens, &[flex_col(), gap(Space::new(1.0, 1.0))])
            .child(name)
            .child(state);
        let face = filled_round(
            rect().width(Size::fill()).height(Size::px(SHEET_ROW)),
            12.0,
            fill_colour,
        )
        .opacity(if selectable { 1.0 } else { 0.5 })
        .tw(
            &tokens,
            &[flex_row(), items(Align::Center), gap(S3), px(S3)],
        )
        .child(session_avatar(row.name.clone(), row.picture.clone()).size(40.0))
        .child(text)
        .maybe_child(row.selected.then(|| {
            // The icon is rasterised after the row is laid out and takes its room then, so the tick has a box of its own that
            // the text's share of the row leaves free: without it the tick lands past the row's right edge.
            rect()
                // ui-lint: allow(the tick's own box: the icon is rasterised after layout, so the row must reserve its room)
                .width(Size::px(IconSize::Text.px()))
                // ui-lint: allow(the tick's own box: the icon is rasterised after layout, so the row must reserve its room)
                .height(Size::px(IconSize::Text.px()))
                .child(
                    symbolic_icon("object-select-symbolic")
                        .size(IconSize::Text)
                        .colour(palette.ink),
                )
        }));
        let face = if self.current {
            outlined_frame(face, 12.0, palette.glass_outline_focus, None)
        } else {
            face
        };
        let accessible = format!("{}, {}", row.name, row.status);
        let selected = row.selected;
        face.component("SheetRow")
            .a11y_role(AccessibilityRole::ListBoxOption)
            .a11y_alt(accessible)
            .a11y_builder(move |node| node.set_selected(selected))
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
                on_current.call(index);
                if selectable && press.tap(&event) {
                    on_event.call(SheetEvent::Choose(uid));
                }
            })
    }
}

// ---- The power panel -----------------------------------------------------------------------------------------------------

/// What the power panel can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    /// Put the computer to sleep.
    Suspend,
    /// Restart it: asks first.
    Restart,
    /// Turn it off: asks first.
    ShutDown,
}

impl PowerAction {
    fn title(self) -> String {
        match self {
            Self::Suspend => crate::tr!("ui-greeter-power-suspend"),
            Self::Restart => crate::tr!("ui-greeter-power-restart"),
            Self::ShutDown => crate::tr!("ui-greeter-power-shut-down"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Suspend => "weather-clear-night-symbolic",
            Self::Restart => "system-reboot-symbolic",
            Self::ShutDown => "system-shutdown-symbolic",
        }
    }

    fn confirms(self) -> bool {
        self != Self::Suspend
    }
}

/// What the power panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerView {
    /// Whether the panel is up.
    pub open: bool,
}

/// What a person did in the power panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerEvent {
    /// An action was chosen (and, for Restart and Shut Down, confirmed).
    Request(PowerAction),
    /// The panel was dismissed.
    Dismiss,
}

/// The panel's width and its distance from the corner (`BsmPowerMenu.qml:69-77`).
const POWER_WIDTH: f32 = 232.0;
/// The height of a row of the panel and the disc behind its icon.
const PANEL_ROW: f32 = 36.0;
const PANEL_DISC: f32 = 24.0;

/// Suspend, Restart and Shut Down in a frosted panel above the bottom right corner (`BsmPowerMenu.qml`). Restart and Shut Down
/// ask first: the rows give way to the question, a confirming row and Cancel. The panel only reports what was chosen; the
/// session manager decides, and its answer is the screen's status line. Up and Down move between rows, Return activates,
/// Escape dismisses, a press outside the panel dismisses.
pub fn power_panel(view: PowerView, on_event: impl Into<EventHandler<PowerEvent>>) -> PowerPanel {
    PowerPanel {
        view,
        on_event: on_event.into(),
    }
}

/// See [`power_panel`].
#[derive(PartialEq)]
pub struct PowerPanel {
    view: PowerView,
    on_event: EventHandler<PowerEvent>,
}

impl Component for PowerPanel {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let open = self.view.open;
        let mut pending = use_state(|| None::<PowerAction>);
        let ids = [use_a11y(), use_a11y(), use_a11y(), use_a11y()];
        let quick = DeskMotion::Quick.duration(&tokens);
        let opacity = use_tween_with(0.0, if open { 1.0 } else { 0.0 }, quick, Function::Linear);

        // A closed panel forgets what it was asked; an open one puts the keyboard on its first row, and on the confirming row
        // after Restart or Shut Down.
        let asked = pending();
        use_side_effect_with_deps(
            &(open, asked),
            move |&(open, asked): &(bool, Option<PowerAction>)| {
                if !open {
                    if asked.is_some() {
                        pending.set(None);
                    }
                    return;
                }
                // Row 0..3 are the three actions; with a question up the confirming row is the first of its own list.
                ids[0].request_focus();
            },
        );
        use_side_effect_with_deps(
            &(open, asked.is_some()),
            move |&(open, asking): &(bool, bool)| {
                if open && asking {
                    ids[0].request_focus();
                }
            },
        );

        let on_event = self.on_event.clone();
        let content: Element = match asked {
            None => {
                let rows: Vec<Element> = [
                    PowerAction::Suspend,
                    PowerAction::Restart,
                    PowerAction::ShutDown,
                ]
                .into_iter()
                .enumerate()
                .map(|(index, action)| {
                    let on_event = on_event.clone();
                    let up = ids[index.saturating_sub(1)];
                    let down = ids[(index + 1).min(2)];
                    PanelRow {
                        title: action.title(),
                        icon: action.icon().to_owned(),
                        // Only the confirming row is in the danger ink: the list's rows are plain (`BsmPowerMenu.qml:98-118`).
                        destructive: false,
                        a11y_id: ids[index],
                        up,
                        down,
                        on_press: EventHandler::new(move |()| {
                            if action.confirms() {
                                pending.set(Some(action));
                            } else {
                                on_event.call(PowerEvent::Request(action));
                            }
                        }),
                    }
                    .into_element()
                })
                .collect();
                rect()
                    .width(Size::fill())
                    .tw(&tokens, &[flex_col(), gap(S1)])
                    .children(rows)
                    .into_element()
            }
            Some(action) => {
                let confirm = {
                    let on_event = on_event.clone();
                    EventHandler::new(move |()| on_event.call(PowerEvent::Request(action)))
                };
                rect()
                    .width(Size::fill())
                    .tw(&tokens, &[flex_col(), gap(S1)])
                    .child(
                        label_style(TextSize::Lg, WEIGHT_MEDIUM)
                            .label_filled(
                                &tokens,
                                crate::tr!("ui-greeter-power-ask", action = action.title()),
                                white(1.0),
                            )
                            .max_lines(1),
                    )
                    .child(
                        DESK_SMALL
                            .paragraph_filled(
                                &tokens,
                                crate::tr!("ui-greeter-power-warning"),
                                white(0.72),
                            )
                            .width(Size::fill()),
                    )
                    .child(PanelRow {
                        title: action.title(),
                        icon: action.icon().to_owned(),
                        destructive: true,
                        a11y_id: ids[0],
                        up: ids[0],
                        down: ids[1],
                        on_press: confirm,
                    })
                    .child(PanelRow {
                        title: crate::tr!("ui-greeter-cancel"),
                        icon: "window-close-symbolic".to_owned(),
                        destructive: false,
                        a11y_id: ids[1],
                        up: ids[0],
                        down: ids[1],
                        on_press: EventHandler::new(move |()| pending.set(None)),
                    })
                    .into_element()
            }
        };

        let tint = panel_tint(tokens.reduce_transparency);
        let key_dismiss = self.on_event.clone();
        let panel = rect()
            .position(
                Position::new_absolute()
                    .right(20.0)
                    .bottom(20.0 + BUTTON_HEIGHT + 8.0),
            )
            .width(Size::px(POWER_WIDTH))
            .opacity(opacity)
            .on_pointer_down(move |event: Event<PointerEventData>| event.stop_propagation())
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if event.key == Key::Named(NamedKey::Escape) {
                    event.stop_propagation();
                    key_dismiss.call(PowerEvent::Dismiss);
                }
            })
            .child(glass(
                16.0,
                tint,
                palette.glass_outline,
                rect()
                    .width(Size::px(POWER_WIDTH))
                    .tw(&tokens, &[p(Space::new(12.0, 12.0))])
                    .child(content),
            ));
        let dismiss = self.on_event.clone();
        rect()
            .component("PowerPanel")
            .width(Size::fill())
            .height(Size::fill())
            .maybe_child(open.then(|| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        dismiss.call(PowerEvent::Dismiss);
                    })
            }))
            .maybe_child(open.then_some(panel))
    }
}

/// A row of the power panel (`SessionRow.qml`): 36 px high, a 24 px round icon on a faint disc, a 13 px label; the destructive
/// actions in the danger ink on a tenth of it at rest.
#[derive(PartialEq)]
struct PanelRow {
    title: String,
    icon: String,
    destructive: bool,
    a11y_id: AccessibilityId,
    up: AccessibilityId,
    down: AccessibilityId,
    on_press: EventHandler<()>,
}

impl Component for PanelRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let focus = use_focus(self.a11y_id);
        let danger = DeskPaint::Danger.color(&tokens);
        let ink = if self.destructive { danger } else { white(1.0) };
        let fill_colour = if pressing() {
            white(0.30)
        } else if hovering() {
            white(0.12)
        } else if self.destructive {
            danger.with_af32(0.1)
        } else {
            CLEAR
        };
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let (up, down) = (self.up, self.down);
        let face = filled_round(
            rect().width(Size::fill()).height(Size::px(PANEL_ROW)),
            9.0,
            fill_colour,
        )
        .tw(
            &tokens,
            &[
                flex_row(),
                items(Align::Center),
                gap(Space::new(10.0, 10.0)),
                px(Space::new(6.0, 6.0)),
            ],
        )
        .child(
            filled_round(
                rect()
                    .width(Size::px(PANEL_DISC))
                    .height(Size::px(PANEL_DISC)),
                PANEL_DISC / 2.0,
                white(0.16),
            )
            .tw(&tokens, &[center()])
            .child(
                symbolic_icon(self.icon.clone())
                    .size(IconSize::Mark)
                    .colour(ink),
            ),
        )
        .child(
            label_style(TextSize::Sm, WEIGHT_NORMAL)
                .label_filled(&tokens, self.title.clone(), ink)
                .max_lines(1),
        );
        let face = if focus() == Focus::Keyboard {
            outlined_frame(face, 9.0, white(1.0), None)
        } else {
            face
        };
        face.component("PanelRow")
            .a11y_id(self.a11y_id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.title.clone())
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
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| match &event.key {
                Key::Named(NamedKey::ArrowDown) => {
                    event.stop_propagation();
                    down.request_focus();
                }
                Key::Named(NamedKey::ArrowUp) => {
                    event.stop_propagation();
                    up.request_focus();
                }
                key if is_activation_key(key) => {
                    event.stop_propagation();
                    key_press.call(());
                }
                _ => {}
            })
    }
}

// ---- The screen ----------------------------------------------------------------------------------------------------------

/// The button at the bottom left corner (`BsmGreeterScreen.qml:121-151`).
#[derive(Clone, Debug, PartialEq)]
pub enum CornerLead {
    /// "Switch user": open the list of accounts.
    SwitchUser,
    /// "Back to NAME": the locked screen is showing another account than its owner's, and this returns to the owner.
    BackTo(String),
}

/// Everything one output of the login screen shows.
#[derive(Clone, Debug, PartialEq)]
pub struct GreeterView {
    /// The account's look: scheme, accent, motion.
    pub look: SessionLook,
    /// The card, the clock and the wallpaper.
    pub screen: ScreenView,
    /// This output takes input. The others draw the picture, the clock, the avatar and the name.
    pub interactive: bool,
    /// A panel is over the clock and the card, which go back.
    pub dimmed: bool,
    /// The activity ring: `Some(spinning)` while the program works, still once it settles.
    pub busy: Option<bool>,
    /// The field and the link show.
    pub show_form: bool,
    /// The startup progress of a launch.
    pub progress: Option<ProgressView>,
    /// A Cancel button under the status line while a power request can still be cancelled.
    pub cancel: bool,
    /// The corner button at the left.
    pub lead: Option<CornerLead>,
    /// The network mark; `None` until the network answers, and where there is no network manager.
    pub network: Option<NetworkState>,
    /// The power button, shown while the session manager is there.
    pub power_button: bool,
    /// The handle of the locked screen, with the swipe area behind it.
    pub handle: bool,
    /// The list of accounts.
    pub sheet: SheetView,
    /// The power panel.
    pub power: PowerView,
    /// Each new value takes the keyboard back to the field.
    pub focus_request: u32,
}

/// What a person did on the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum GreeterEvent {
    /// The answer was sent (the arrow of the field).
    Submit,
    /// "Try again".
    Retry,
    /// "Switch user", or the handle.
    OpenAccounts,
    /// "Back to NAME".
    BackToOwner,
    /// A swipe on the locked screen's bottom area ended, this far (negative is up).
    Swipe(f32),
    /// The power button.
    TogglePower,
    /// Cancel under the status line.
    Cancel,
    /// A button of the failed launch.
    Progress(ProgressAction),
    /// A row of the list was chosen, or the list was dismissed.
    Sheet(SheetEvent),
    /// An action of the power panel was chosen, or the panel was dismissed.
    Power(PowerEvent),
    /// The field gained or lost the keyboard focus.
    FieldFocus(bool),
}

/// One output of the login screen (`BsmGreeterScreen.qml`): the lock's screen with the corner controls, the startup progress,
/// the swipe area and handle, the list of accounts and the power panel. The same tree draws the locked screen: the handle and
/// "Back to NAME" are what makes it one.
pub fn greeter_screen(
    view: GreeterView,
    on_event: impl Into<EventHandler<GreeterEvent>>,
) -> GreeterScreen {
    GreeterScreen {
        view,
        on_event: on_event.into(),
    }
}

/// See [`greeter_screen`].
#[derive(PartialEq)]
pub struct GreeterScreen {
    view: GreeterView,
    on_event: EventHandler<GreeterEvent>,
}

impl Component for GreeterScreen {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let on_event = self.on_event.clone();
        let mut look = view.look.clone();
        look.wallpaper_shown = view.screen.wallpaper.is_some();

        let submit = on_event.clone();
        let retry = on_event.clone();
        let mut screen: SessionScreen = session_screen(
            view.screen.clone(),
            move |()| submit.call(GreeterEvent::Submit),
            move |()| retry.call(GreeterEvent::Retry),
        )
        .dimmed(view.dimmed)
        .crossfade(true)
        .interactive(view.interactive)
        .show_form(view.show_form)
        .field_focus(view.focus_request, {
            let on_event = on_event.clone();
            move |held: bool| on_event.call(GreeterEvent::FieldFocus(held))
        });
        if let Some(spinning) = view.busy {
            screen = screen.busy(spinning);
        }

        // Under the status line: the startup progress, and the Cancel of a request that can still be cancelled.
        let mut slot: Vec<Element> = Vec::new();
        if let Some(progress) = &view.progress {
            let mut progress = progress.clone();
            progress.actions &= view.interactive;
            let on_event = on_event.clone();
            slot.push(
                session_progress(progress, move |action| {
                    on_event.call(GreeterEvent::Progress(action))
                })
                .into_element(),
            );
        }
        if view.cancel && view.interactive {
            let on_event = on_event.clone();
            slot.push(
                rect()
                    .width(Size::fill())
                    .tw(&tokens, &[flex_row(), justify(Align::Center)])
                    .child(session_button(crate::tr!("ui-greeter-cancel"), move |()| {
                        on_event.call(GreeterEvent::Cancel)
                    }))
                    .into_element(),
            );
        }
        if !slot.is_empty() {
            screen = screen.card_content(
                rect()
                    .width(Size::fill())
                    .tw(&tokens, &[flex_col(), gap(S2)])
                    .children(slot),
            );
        }

        let mut leading: Vec<Element> = Vec::new();
        match &view.lead {
            Some(CornerLead::SwitchUser) => {
                let on_event = on_event.clone();
                leading.push(
                    session_button(crate::tr!("ui-greeter-switch-user"), move |()| {
                        on_event.call(GreeterEvent::OpenAccounts)
                    })
                    .icon("avatar-default-symbolic")
                    .into_element(),
                );
            }
            Some(CornerLead::BackTo(owner)) => {
                let on_event = on_event.clone();
                leading.push(
                    session_button(
                        crate::tr!("ui-greeter-back-to", owner = owner.as_str()),
                        move |()| on_event.call(GreeterEvent::BackToOwner),
                    )
                    .icon("go-previous-symbolic")
                    .into_element(),
                );
            }
            None => {}
        }
        screen = screen.corner_leading(leading);

        let mut trailing: Vec<Element> = Vec::new();
        if let Some(network) = view.network {
            trailing.push(session_network_pill(network).into_element());
        }
        if view.power_button {
            let on_event = on_event.clone();
            trailing.push(
                session_button("", move |()| on_event.call(GreeterEvent::TogglePower))
                    .icon("system-shutdown-symbolic")
                    .name(crate::tr!("ui-greeter-power-options"))
                    .into_element(),
            );
        }
        screen = screen.corner_trailing(trailing);

        if view.handle {
            let swipe = on_event.clone();
            let open = on_event.clone();
            screen = screen.gesture(session_gesture(
                move |travelled: f32| swipe.call(GreeterEvent::Swipe(travelled)),
                move |()| open.call(GreeterEvent::OpenAccounts),
            ));
        }

        if view.interactive {
            let sheet = on_event.clone();
            let power = on_event.clone();
            screen = screen.overlay(
                rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .child(power_panel(view.power, move |event: PowerEvent| {
                        power.call(GreeterEvent::Power(event))
                    }))
                    .child(
                        rect()
                            .position(Position::new_absolute().top(0.0).left(0.0))
                            .width(Size::fill())
                            .height(Size::fill())
                            .child(account_sheet(
                                view.sheet.clone(),
                                move |event: SheetEvent| sheet.call(GreeterEvent::Sheet(event)),
                            )),
                    ),
            );
        }
        session_look(look, screen)
    }
}
