//! The control centre's media card: `MediaControls.qml` in its compact form (`ControlCentreMedia.qml`).
//!
//! A rounded elevated card, 16 px round, with 12 px inside it: the artwork tile (48 px, a click on it opens the picture at full
//! width), the title and the artist, the seek slider when the player reports a position and a length, and a row of the time
//! played, previous, play or pause, next and the time in all. With no player it says "Not Playing" and its buttons are
//! off. With more than one player a 32 px row on top steps between them.

use std::path::PathBuf;

use freya::prelude::*;

use crate::component::ComponentName;

use super::animated_count;
use super::marquee::marquee_text;
use super::slider::seek_slider;
use super::symbolic::symbolic_icon;
use crate::controls::press::use_press;
use crate::media::{artwork, format_time};
use crate::motion::Focusable;
use crate::style::*;
use crate::surface::{is_activation_key, mix, use_tokens};
use crate::typography::TextStyle;

/// The artwork at the width the card has when its tile is opened: a click on the tile shows the picture whole.
const ART_FULL: f32 = 360.0;

/// The words of the card, kept together so a catalogue can replace them (the QML's own English).
mod words {
    pub const NOT_PLAYING: &str = "Not Playing";
    pub const MUSIC_AND_AUDIO: &str = "Music and audio";
    pub const POSITION: &str = "Position";
    pub const PREVIOUS: &str = "Previous";
    pub const NEXT: &str = "Next";
    pub const PAUSE: &str = "Pause";
    pub const PLAY: &str = "Play";
    pub const PREVIOUS_PLAYER: &str = "Previous player";
    pub const NEXT_PLAYER: &str = "Next player";
}

/// What the card asks of the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompactMediaAction {
    PlayPause,
    Previous,
    Next,
    /// Move to a position, in seconds.
    Seek(f64),
    /// Show the next (`1`) or the previous (`-1`) player.
    Player(i32),
}

/// What the player shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompactMediaState {
    pub title: String,
    pub artist: String,
    /// The player's name: the title's stand-in when it plays nothing, and the selector's label.
    pub identity: String,
    pub art: Option<PathBuf>,
    pub playing: bool,
    pub position: f64,
    pub length: Option<f64>,
    pub can_play: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_seek: bool,
}

/// The card for `state`; `on_action` hears what was pressed.
pub fn compact_media_card(
    state: CompactMediaState,
    on_action: impl Into<EventHandler<CompactMediaAction>>,
) -> CompactMediaCard {
    CompactMediaCard {
        state,
        players: 0,
        index: 0,
        on_action: on_action.into(),
    }
}

/// See [`compact_media_card`].
#[derive(PartialEq)]
pub struct CompactMediaCard {
    state: CompactMediaState,
    players: usize,
    index: usize,
    on_action: EventHandler<CompactMediaAction>,
}

impl CompactMediaCard {
    /// How many players there are and which one is shown (`playerOptions`): more than one adds the selector row.
    pub fn players(mut self, count: usize, index: usize) -> Self {
        self.players = count;
        self.index = index;
        self
    }
}

/// A round 40 px button of the transport row, or a 32 px one of the selector (`MediaControls.qml:561-671`).
#[derive(PartialEq)]
struct Round {
    icon: String,
    label: String,
    side: f32,
    primary: bool,
    enabled: bool,
    on_press: EventHandler<()>,
}

impl Component for Round {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let accent = Paint::Accent.color(&tokens);
        let light = DeskPaint::Highlight.color(&tokens);
        let face = if self.primary {
            if pressing() {
                mix(accent, light, 0.08)
            } else if hovering() {
                mix(accent, light, 0.16)
            } else {
                accent
            }
        } else if pressing() {
            DeskPaint::Pressed.color(&tokens)
        } else if hovering() {
            DeskPaint::Hover.color(&tokens)
        } else {
            Paint::Transparent.color(&tokens)
        };
        let ink = if self.primary {
            DeskPaint::Background
        } else {
            DeskPaint::Text
        };
        let glyph = symbolic_icon(self.icon.clone())
            .size(if self.primary {
                IconSize::Large
            } else {
                IconSize::Control
            })
            .paint(Paint::Desk(ink));
        rect()
            .component("MediaButton")
            .a11y_id(a11y_id)
            .a11y_focusable(self.enabled)
            .a11y_enabled(self.enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .width(Size::px(self.side))
            .height(Size::px(self.side))
            .tw(
                &tokens,
                &[rounded_px(self.side / 2.0), fill(face), center()],
            )
            .opacity(if self.enabled { 1.0 } else { 0.4 })
            .maybe(self.enabled, |button| {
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
                            a11y_id.request_focus();
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            key_press.call(());
                        }
                    })
            })
            .child(glyph)
            .focusable_inside(focus())
    }
}

fn seconds(value: i64) -> String {
    format_time(value as f64)
}

impl Component for CompactMediaCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut expanded = use_state(|| false);
        let state = &self.state;
        let title = if !state.title.is_empty() {
            state.title.clone()
        } else if !state.identity.is_empty() {
            state.identity.clone()
        } else {
            words::NOT_PLAYING.to_owned()
        };
        let artist = if !state.artist.is_empty() {
            state.artist.clone()
        } else if !state.identity.is_empty() {
            state.identity.clone()
        } else {
            words::MUSIC_AND_AUDIO.to_owned()
        };
        let send = |action: CompactMediaAction| {
            let on_action = self.on_action.clone();
            move |()| on_action.call(action)
        };
        let button = |icon: &str, label: &str, action: CompactMediaAction, enabled: bool| Round {
            icon: icon.to_owned(),
            label: label.to_owned(),
            side: 40.0,
            primary: false,
            enabled,
            on_press: EventHandler::new(send(action)),
        };
        let art = rect()
            .tw(
                &tokens,
                &[
                    w(Dim::Box12),
                    h(Dim::Box12),
                    rounded(Radius::Control),
                    bg(Paint::Desk(DeskPaint::Bar)),
                    center(),
                ],
            )
            .on_press(move |_| expanded.set(!expanded()))
            .child(if state.art.is_some() {
                artwork(state.art.clone(), title.clone())
                    .side(48.0)
                    .into_element()
            } else {
                symbolic_icon("audio-x-generic-symbolic")
                    .paint(Paint::Desk(DeskPaint::Text))
                    .into_element()
            });
        let heading = DESK_TEXT_STRONG;
        let head = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    grow_children(),
                    w_full(),
                    items(Align::Center),
                    gap(space::PAD),
                ],
            )
            .child(art)
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .tw(&tokens, &[flex_col(), gap(space::TEXT_GAP)])
                    .child(marquee_text(title.clone()).style(heading))
                    .child(
                        DESK_CAPTION
                            .label(&tokens, artist)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            );
        let seek = state
            .length
            .filter(|length| *length > 0.0 && state.can_seek)
            .map(|length| {
                let on_action = self.on_action.clone();
                seek_slider(state.position.min(length), move |value: f64| {
                    on_action.call(CompactMediaAction::Seek(value));
                })
                .range(0.0, length)
                .wheel(
                    super::slider::MEDIA_SEEK_WHEEL,
                    super::slider::MEDIA_SEEK_SECONDS,
                )
                .label(words::POSITION)
            });
        let time = |value: f64| {
            animated_count(value.max(0.0).round() as i64)
                .style(DESK_CAPTION)
                .format(seconds)
                .step_values(false)
        };
        let timed = state.length.is_some();
        let transport = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    grow_children(),
                    gap(S2),
                    w_full(),
                    items(Align::Center),
                ],
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .tw(&tokens, &[flex_row()])
                    .maybe_child(timed.then(|| time(state.position))),
            )
            .child(button(
                "media-skip-backward-symbolic",
                words::PREVIOUS,
                CompactMediaAction::Previous,
                state.can_previous,
            ))
            .child(Round {
                icon: if state.playing {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                }
                .to_owned(),
                label: if state.playing {
                    words::PAUSE
                } else {
                    words::PLAY
                }
                .to_owned(),
                side: 40.0,
                primary: true,
                enabled: state.can_play,
                on_press: EventHandler::new(send(CompactMediaAction::PlayPause)),
            })
            .child(button(
                "media-skip-forward-symbolic",
                words::NEXT,
                CompactMediaAction::Next,
                state.can_next,
            ))
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .tw(&tokens, &[flex_row(), justify(Align::End)])
                    .maybe_child(state.length.map(time)),
            );
        let selector = (self.players > 1).then(|| {
            let ident = TextStyle { ..DESK_CAPTION };
            rect()
                .tw(
                    &tokens,
                    &[
                        flex_row(),
                        grow_children(),
                        w_full(),
                        h(Dim::Box8),
                        items(Align::Center),
                        gap(S2),
                    ],
                )
                .child(Round {
                    icon: "go-previous-symbolic".to_owned(),
                    label: words::PREVIOUS_PLAYER.to_owned(),
                    side: 32.0,
                    primary: false,
                    enabled: true,
                    on_press: EventHandler::new(send(CompactMediaAction::Player(-1))),
                })
                .child(
                    rect()
                        .width(Size::flex(1.0))
                        .tw(&tokens, &[flex_row(), justify(Align::Center), gap(S2)])
                        .child(ident.label(&tokens, state.identity.clone()).max_lines(1))
                        .child(
                            DESK_CAPTION
                                .label(&tokens, format!("{} / {}", self.index + 1, self.players)),
                        ),
                )
                .child(Round {
                    icon: "go-next-symbolic".to_owned(),
                    label: words::NEXT_PLAYER.to_owned(),
                    side: 32.0,
                    primary: false,
                    enabled: true,
                    on_press: EventHandler::new(send(CompactMediaAction::Player(1))),
                })
        });
        let big_art = expanded().then(|| {
            rect()
                .width(Size::px(ART_FULL))
                .height(Size::px(ART_FULL))
                .child(artwork(state.art.clone(), title.clone()).side(ART_FULL))
        });
        rect()
            .component("CompactMediaCard")
            .width(Size::fill())
            .tw(
                &tokens,
                &[
                    p(space::PAD),
                    gap(S2),
                    rounded(Radius::Card),
                    bg(Paint::Desk(DeskPaint::Elevated)),
                ],
            )
            .maybe_child(selector)
            .maybe_child(big_art)
            .child(head)
            .maybe_child(seek)
            .child(transport)
    }
}
