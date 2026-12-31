//! What the card is drawn with: bingux-ui components wired to the [`Model`] and to the [`Actions`] the plugin answers with.
//!
//! The root reads the model's states and draws the overview or the page on top of it, sliding between them as
//! `ControlCentre.qml` does (160 ms out cubic, 12 px of travel). What a press asks for goes out through [`Actions`], so the views
//! know nothing of the host, the compositor or a service, and the tests give them a recording stand-in.

pub mod overview;
pub mod pages;
pub mod session;
pub mod tailscale;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub use bingux_ui::desktop::CompactMediaAction;
use bingux_ui::desktop::{
    StateMessage, StateTone, desk_icon_button, seek_slider, segment_rail, state_message,
};
use bingux_ui::desktop::{VOLUME_WHEEL, VOLUME_WHEEL_SIZE};
use bingux_ui::embed::view::*;
use bingux_ui::focus::{keyboard_focus_label, provide_focus_hand_off};
use bingux_ui::layout::divider_in;
use bingux_ui::motion::use_tween_curve;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::{Curve, DESK_CAPTION, DESK_HEADING, DeskPaint, Paint};

use crate::model::{Level, Model, Page, SessionAction};

/// The card's content width: `Theme.notificationWidth`.
pub const CONTENT_WIDTH: f32 = bingux_ui::style::Desk::NOTIFICATION_WIDTH;
/// The card's padding: `Theme.popupPadding`.
pub const PADDING: f32 = 16.0;
/// The card's width.
pub const CARD_WIDTH: f64 = 416.0;
/// The name of the back button of a page (`ControlCentreDetails.qml:343`).
pub const BACK: &str = "Back to Control Centre";

/// What the views ask of the plugin.
pub trait Actions {
    /// Open a page, or the overview with `None`. `input` picks the microphone tab of the sound page.
    fn page(&self, page: Option<Page>, input: bool);
    /// Open Settings on a panel (`""` for none) and close the card.
    fn settings(&self, panel: &str);
    fn lock(&self);
    /// Set the level of the output or the microphone; a move also unmutes.
    fn volume(&self, input: bool, value: f64);
    fn mute(&self, input: bool);
    fn select_device(&self, input: bool, id: u64);
    fn wifi_power(&self, on: bool);
    fn connection(&self, uuid: &str, up: bool);
    fn bluetooth_power(&self, on: bool);
    fn bluetooth_device(&self, mac: &str, connect: bool);
    fn bluetooth_search(&self);
    fn dnd(&self, on: bool);
    fn night_light(&self, on: bool);
    fn power_profile(&self, name: &str);
    fn awake(&self);
    fn vpn(&self, id: &str, on: bool);
    fn show_control(&self, name: &str, on: bool);
    fn public_details(&self, open: bool);
    /// Open the Tailscale page over the VPN page, or go back to the VPN page.
    fn tailscale_open(&self, open: bool);
    /// Change the Tailscale page's own state (its tab, search, sort, source, choice and row).
    fn tailscale_edit(&self, edit: &dyn Fn(&mut crate::tailscale::State));
    /// Apply the exit node the person chose.
    fn tailscale_apply(&self);
    /// Turn one of Tailscale's flags on or off.
    fn tailscale_flag(&self, flag: &str, on: bool);
    /// Copy a node's first address to the clipboard.
    fn tailscale_copy(&self, id: &str);
    /// Choose a session action to confirm, or go back to the list with `None`.
    fn session_choose(&self, action: Option<SessionAction>);
    fn session_run(&self, action: SessionAction);
    fn media(&self, action: CompactMediaAction);
    /// Close the card.
    fn close(&self);
}

/// What every view needs.
#[derive(Clone)]
pub struct Ctx {
    pub model: Model,
    pub actions: Rc<dyn Actions>,
    /// Where the root writes how tall it turned out, for the host to size the card by.
    pub height: Rc<Cell<f32>>,
}

impl PartialEq for Ctx {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.actions, &other.actions)
    }
}

/// The root of the card.
#[derive(Clone, PartialEq)]
pub struct Root {
    pub ctx: Ctx,
}

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let model = self.ctx.model;
        let data = model.data.read().clone();
        let view = model.view.read().clone();
        let mut last = use_state(|| Page::Network);
        if let Some(page) = view.page {
            last.set_if_modified(page);
        }
        let progress = use_tween_curve(
            if view.page.is_some() { 1.0 } else { 0.0 },
            if tokens.reduced_motion { 0 } else { 160 },
            Curve::OutCubic,
        );
        self.hand_off_keyboard(view.page);
        let page = view.page.unwrap_or_else(|| *last.read());
        let actions = &self.ctx.actions;
        // The page being shown sets the card's height (`controlsHeight`); the one going stays where it was, over it.
        // Each layer has its own key: with none, the page that replaces the overview takes its place in the tree and its controls
        // are the overview's, made over (a back button that is an account button with another name), so nothing on the page
        // is made when it appears and nothing can take the keyboard then.
        let layer = |element: Element, leaving: bool, key: &'static str| -> Rect {
            let mut layer = rect().key(key).width(Size::fill());
            if leaving {
                layer = layer.position(Position::new_absolute().top(0.0).left(0.0));
            }
            layer.child(element)
        };
        let overview = (progress < 1.0).then(|| {
            layer(
                overview::overview(&data, actions),
                view.page.is_some(),
                "overview",
            )
            .opacity(1.0 - progress)
            .offset_x(-progress * 12.0)
        });
        let detail = (progress > 0.0).then(|| {
            layer(
                pages::page(page, &data, &view, actions),
                view.page.is_none(),
                "page",
            )
            .opacity(progress)
            .offset_x((1.0 - progress) * 12.0)
        });
        let body = rect()
            .width(Size::px(CONTENT_WIDTH))
            .maybe_child(overview)
            .maybe_child(detail);
        // The card follows its content's height over 180 ms along out cubic (`ControlCentre.qml:143-148`), but not while it is
        // opening (`revealScale === 1`): the first 250 ms it jumps. Nor does it grow from nothing to its first height: that is the
        // size it appears at, whenever its first layout comes. A machine that is slow to lay the card out (the first root of a
        // process, a busy compositor) would otherwise find the 250 ms over before the card had a height, and open it by animating
        // it from 0 over 180 ms.
        let mut natural = use_state(|| 0.0_f32);
        // The first layout of a page that has just been made can be partial (the overview's was its header alone for a frame, and the
        // card followed it down and back up). The height the card follows is held for the first two layouts after a page change, or
        // for `HELD_RENDERS` renders if fewer come: `raw` is the latest layout, `natural` the one the card follows.
        let raw = use_hook(|| Rc::new(Cell::new(0.0_f32)));
        let layouts = use_hook(|| Rc::new(Cell::new(0_u32)));
        let renders = use_hook(|| Rc::new(Cell::new(0_u32)));
        let held = use_hook(|| Rc::new(Cell::new(false)));
        let shown_page = use_hook(|| Rc::new(Cell::new(view.page)));
        if shown_page.replace(view.page) != view.page {
            layouts.set(0);
            renders.set(0);
            held.set(true);
        }
        renders.set(renders.get() + 1);
        if held.get() && (layouts.get() >= HELD_LAYOUTS || renders.get() > HELD_RENDERS) {
            held.set(false);
        }
        if !held.get() && raw.get() > 0.0 {
            natural.set_if_modified(raw.get());
        }
        let mounted = use_state(Instant::now);
        let measured = use_hook(|| Rc::new(Cell::new(false)));
        let settled = mounted.peek().elapsed() >= SETTLE && measured.get();
        let animated = use_tween_curve(
            natural(),
            if tokens.reduced_motion || !settled {
                0
            } else {
                HEIGHT_MS
            },
            Curve::OutCubic,
        );
        if natural() > 0.0 {
            measured.set(true);
        }
        let shown = if natural() > 0.0 { animated } else { 0.0 };
        self.ctx.height.set(shown);
        rect()
            .width(Size::px(CARD_WIDTH as f32 - 2.0))
            .overflow(Overflow::Clip)
            .maybe(shown > 0.0, |card| card.height(Size::px(shown)))
            .child(
                rect()
                    .width(Size::fill())
                    .padding(PADDING - 1.0)
                    .on_sized(move |event: Event<SizedEventData>| {
                        let height = event.area.height();
                        raw.set(height);
                        layouts.set(layouts.get() + 1);
                        if held.get() && layouts.get() >= HELD_LAYOUTS {
                            held.set(false);
                        }
                        if !held.get() {
                            natural.set_if_modified(height);
                        }
                    })
                    .child(body),
            )
    }
}

impl Root {
    /// The keyboard goes with a page (`ControlCentre.qml:89-123`). A page that a control opened while the keyboard was on it takes
    /// the keyboard on its back button, and a page that is left with the keyboard on its back button gives the keyboard back to
    /// the control that opened it. The controls take it when they are made: the page's when it appears, the overview's when it
    /// comes back. The Customise page has no opener (`openDetail("customise", null, "")`) and keeps what the keyboard did.
    fn hand_off_keyboard(&self, page: Option<Page>) {
        let hand_off = provide_focus_hand_off();
        let opener = use_hook(|| Rc::new(RefCell::new(None::<String>)));
        let seen = use_hook(|| Rc::new(Cell::new(None::<Page>)));
        let before = seen.replace(page);
        match (before, page) {
            (None, Some(page)) if page != Page::Customise => {
                *opener.borrow_mut() = keyboard_focus_label();
                if opener.borrow().is_some() {
                    hand_off.to(BACK);
                }
            }
            (Some(_), None) => {
                let opener = opener.borrow_mut().take();
                let from_back =
                    keyboard_focus_label().is_some_and(|label| label.starts_with("Back to "));
                if let (Some(opener), true) = (opener, from_back) {
                    hand_off.to(opener);
                }
            }
            _ => {}
        }
    }
}

/// How long the card takes to follow a change of its content's height.
const HEIGHT_MS: u64 = 180;
/// How many layouts after a page change the card's followed height waits for: the first can be partial.
const HELD_LAYOUTS: u32 = 2;
/// How many renders after a page change it waits for them at most.
const HELD_RENDERS: u32 = 3;
/// The card opens in 160 ms; its height does not animate before this has passed.
const SETTLE: Duration = Duration::from_millis(250);

/// The back button, the title and what sits at the end of the header of a page (`ControlCentreDetails.qml:339-376`).
pub fn page_header(
    title: &str,
    medium: bool,
    back_label: &str,
    on_back: Rc<dyn Fn()>,
    trailing: Option<Element>,
) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    let style = if medium {
        bingux_ui::prelude::TextStyle {
            weight: FontWeight::MEDIUM,
            ..DESK_HEADING
        }
    } else {
        DESK_HEADING
    };
    rect()
        .horizontal()
        .content(Content::Flex)
        .width(Size::fill())
        .cross_align(Alignment::Center)
        .spacing(8.0)
        .child(desk_icon_button(
            "go-previous-symbolic",
            back_label,
            move |()| on_back(),
        ))
        .child(
            rect()
                .width(Size::flex(1.0))
                .child(style.label(&tokens, title.to_owned()).max_lines(1)),
        )
        .maybe_child(trailing)
        .into_element()
}

/// A volume row (`AudioLevel.qml`): the mute button, the slider, the readout and the chevron that opens the sound page.
pub fn level_row(level: &Level, input: bool, chevron: bool, actions: &Rc<dyn Actions>) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    let maximum = if input { 1.0 } else { 1.5 };
    let icon = if input {
        if level.muted {
            "audio-input-microphone-muted-symbolic"
        } else {
            "audio-input-microphone-symbolic"
        }
    } else {
        output_icon(level)
    };
    let noun = if input { "microphone" } else { "volume" };
    let mute_label = if level.muted {
        format!("Unmute {noun}")
    } else {
        format!("Mute {noun}")
    };
    let readout = if level.ready {
        format!("{}%", (level.volume * 100.0).round() as i64)
    } else {
        "\u{2014}".to_owned()
    };
    let (mute, move_to, open) = (Rc::clone(actions), Rc::clone(actions), Rc::clone(actions));
    let slider = seek_slider(level.volume.min(maximum), move |value: f64| {
        move_to.volume(input, value);
    })
    .range(0.0, maximum)
    .step(0.05)
    .wheel(VOLUME_WHEEL, VOLUME_WHEEL_SIZE)
    .muted(level.muted || !level.ready)
    .enabled(level.ready)
    .label(if input { "Microphone volume" } else { "Volume" });
    let slider = if input {
        slider
    } else {
        slider.warning_from(1.0)
    };
    rect()
        .horizontal()
        .content(Content::Flex)
        .width(Size::fill())
        .height(Size::px(36.0))
        .cross_align(Alignment::Center)
        .spacing(8.0)
        .child(
            desk_icon_button(icon, mute_label, move |()| mute.mute(input))
                .highlighted(level.muted)
                .enabled(level.ready),
        )
        .child(rect().width(Size::flex(1.0)).child(slider))
        .child(
            rect()
                .width(Size::px(40.0))
                .horizontal()
                .main_align(Alignment::End)
                .child(DESK_CAPTION.label(&tokens, readout).max_lines(1)),
        )
        .maybe_child(chevron.then(|| {
            desk_icon_button(
                "go-next-symbolic",
                if input {
                    "Input devices"
                } else {
                    "Output devices"
                },
                move |()| open.page(Some(Page::Audio), input),
            )
        }))
        .into_element()
}

/// The output's icon by level (`audioIconName`): muted, low under 0.34, medium under 0.67, else high.
pub fn output_icon(level: &Level) -> &'static str {
    if level.muted || level.volume <= 0.0 {
        "audio-volume-muted-symbolic"
    } else if level.volume < 0.34 {
        "audio-volume-low-symbolic"
    } else if level.volume < 0.67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

/// A one-pixel line in the outline colour at `opacity`.
pub fn separator(opacity: f32) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    divider_in(&tokens, Paint::Desk(DeskPaint::Outline))
        .opacity(opacity)
        .into_element()
}

/// The output and microphone tabs (`SegmentedControl` with `output` and `input`).
pub fn audio_tabs(input: bool, actions: &Rc<dyn Actions>) -> Element {
    let select = Rc::clone(actions);
    segment_rail(
        vec![
            ("output".to_owned(), "Output".to_owned()),
            ("input".to_owned(), "Input".to_owned()),
        ],
        if input { "input" } else { "output" },
        move |key: String| select.page(Some(Page::Audio), key == "input"),
    )
    .fill()
    .into_element()
}

/// A message inside a list: no glyph, muted.
pub fn message(title: &str) -> Element {
    state_message(StateTone::Neutral, "", title).into_element()
}

/// A message inside a list that says what failed: the danger glyph and the text colour.
pub fn failure(title: impl Into<String>) -> StateMessage {
    state_message(StateTone::Danger, "dialog-error-symbolic", title)
}
