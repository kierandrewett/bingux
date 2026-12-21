//! The cards of the dock's app menu: a media player's controls (`MediaControls.qml`) and one notification
//! (`NotificationStack.qml` in history mode, on the menu's raised card colour).
//!
//! Both are drawn from what a host reads and report what the person did as a message; neither has a player or a notification
//! store, so a test and the taxonomy show every state. A card is whole-width content of a menu
//! ([`desk_menu_content`](super::desk_menu_content)): [`MEDIA_HEIGHT`] and [`note_height`] say how tall each is.

use freya::prelude::*;

use crate::app_icon::app_icon;
use crate::component::ComponentName;

use super::marquee::marquee_text;
use super::slider::seek_slider;
use super::symbolic::symbolic_icon;
use crate::style::desktop::{DESK_CAPTION, DESK_HEADING, DESK_TEXT, space};
use crate::style::*;
use crate::surface::{Interaction, ink_on, mix, use_tokens};
use crate::typography::Ink;

/// The corner radius of a card inside a menu: `Theme.menuWidgetRadius`, the menu's 20 less its 8 px inset (`insetRadius(20, 8)`).
const RADIUS: f32 = 12.0;
/// The album art of a player (`smallArtSize`: twice the control height).
const ART: f32 = 72.0;
/// The seek bar's height (`Theme.sliderControlHeight`).
const SEEK: f32 = 24.0;
/// A transport button (`MediaButton`: the control height and a gap) is a circle this wide.
const BUTTON: f32 = 44.0;
/// How far a transport button's fill is lightened while the pointer is on it and while it is down (`accentHover`, `accentPressed`).
const LIGHTEN_HOVER: f32 = 0.16;
const LIGHTEN_PRESSED: f32 = 0.08;
/// The gap between rows of a card and the card's padding (`Theme.gap`, `Theme.padding`).
const GAP: f32 = 8.0;
const PAD: f32 = 12.0;

/// How tall a player's card is: its padding, the title row, the seek bar and the transport row, a gap apart.
pub const MEDIA_HEIGHT: f32 = PAD + ART + GAP + SEEK + GAP + BUTTON + PAD;

/// The words of a player's card, kept together so a catalogue can replace them (the QML's own English).
mod words {
    pub const NOT_PLAYING: &str = "Not Playing";
    pub const MUSIC_AND_AUDIO: &str = "Music and audio";
    pub const POSITION: &str = "Playback position";
    pub const BACK: &str = "Back 10 seconds";
    pub const FORWARD: &str = "Forward 10 seconds";
    pub const PREVIOUS: &str = "Previous track";
    pub const NEXT: &str = "Next track";
    pub const PAUSE: &str = "Pause";
    pub const PLAY: &str = "Play";
}

/// What the person asked of a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaAction {
    Previous,
    /// Play when it is paused, pause when it plays.
    Toggle,
    Next,
    /// Seek to a position, in seconds.
    Seek(f64),
}

/// What a player card shows. `position` and `length` are seconds; a `length` of 0 has no seek bar and no times.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaView {
    pub title: String,
    pub artist: String,
    /// The album art's file, or empty.
    pub art: String,
    pub playing: bool,
    pub position: f64,
    pub length: f64,
    pub can_previous: bool,
    pub can_toggle: bool,
    pub can_next: bool,
    pub can_seek: bool,
    /// Seek buttons in place of track buttons (long-form video): the icons say so.
    pub seeks: bool,
}

/// `MediaMatch.timeLabel`: minutes and zero-padded seconds, `3:07`.
pub fn time_label(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0).floor() as u64
    } else {
        0
    };
    format!("{}:{:02}", total / 60, total % 60)
}

/// A media player's card in the colours of its app's icon (`accent`, or the desktop's own when `None`).
pub fn media_card(view: MediaView, on_action: impl Into<EventHandler<MediaAction>>) -> MediaCard {
    MediaCard {
        view,
        accent: None,
        on_action: on_action.into(),
    }
}

/// See [`media_card`].
#[derive(PartialEq)]
pub struct MediaCard {
    view: MediaView,
    accent: Option<Color>,
    on_action: EventHandler<MediaAction>,
}

impl MediaCard {
    /// The fill of the play button and the seek bar, as the app's icon gives it.
    pub fn accent(mut self, accent: Color) -> Self {
        self.accent = Some(accent);
        self
    }
}

impl Component for MediaCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let accent = self.accent.unwrap_or_else(|| Paint::Accent.color(&tokens));
        let has_time = view.length > 0.0;
        let art: Element = if view.art.is_empty() {
            rect()
                .tw(&tokens, &[w(Dim::Box18), h(Dim::Box18), center()])
                .child(
                    symbolic_icon("audio-x-generic-symbolic").paint(Paint::Desk(DeskPaint::Muted)),
                )
                .into_element()
        } else {
            ImageViewer::new(std::path::PathBuf::from(view.art.clone()))
                .width(Size::px(ART))
                .height(Size::px(ART))
                .into_element()
        };
        let art = rect()
            .tw(
                &tokens,
                &[
                    w(Dim::Box18),
                    h(Dim::Box18),
                    bg(Paint::Desk(DeskPaint::Bar)),
                    rounded_px(RADIUS - 4.0),
                    clip(),
                ],
            )
            .child(art);
        let text = rect()
            .tw(&tokens, &[flex_col(), w_flex(), justify(Align::Center)])
            .child(
                marquee_text(if view.title.is_empty() {
                    words::NOT_PLAYING
                } else {
                    &view.title
                })
                .style(DESK_HEADING),
            )
            .child(
                DESK_CAPTION
                    .label(
                        &tokens,
                        if view.artist.is_empty() {
                            words::MUSIC_AND_AUDIO
                        } else {
                            &view.artist
                        },
                    )
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            );
        let title_row = rect()
            .tw(&tokens, &[flex_row(), w_full(), h(Dim::Box18), gap(S4)])
            .child(art)
            .child(text);
        let on_seek = self.on_action.clone();
        let seek = rect()
            .tw(&tokens, &[w_full(), h(Dim::Box6)])
            .maybe(has_time, |row| {
                row.child(
                    seek_slider(view.position, move |position: f64| {
                        on_seek.call(MediaAction::Seek(position));
                    })
                    .range(0.0, view.length)
                    .step(1.0)
                    .enabled(view.can_seek)
                    .accent(Paint::Accent)
                    .label(words::POSITION),
                )
            });
        let time = |seconds: f64| {
            DESK_CAPTION
                .label(
                    &tokens,
                    if has_time {
                        time_label(seconds)
                    } else {
                        String::new()
                    },
                )
                .max_lines(1)
        };
        let (previous, next) = if view.seeks {
            (
                "media-seek-backward-symbolic",
                "media-seek-forward-symbolic",
            )
        } else {
            (
                "media-skip-backward-symbolic",
                "media-skip-forward-symbolic",
            )
        };
        let toggle = if view.playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        let on = self.on_action.clone();
        let transport = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    w_full(),
                    h(Dim::Box11),
                    items(Align::Center),
                    gap(S2),
                ],
            )
            .child(rect().tw(&tokens, &[w_flex()]).child(time(view.position)))
            .child(TransportButton {
                icon: previous.to_owned(),
                label: if view.seeks {
                    words::BACK
                } else {
                    words::PREVIOUS
                }
                .to_owned(),
                enabled: view.can_previous,
                primary: false,
                accent,
                on_press: {
                    let on = on.clone();
                    EventHandler::from(move |()| on.call(MediaAction::Previous))
                },
            })
            .child(TransportButton {
                icon: toggle.to_owned(),
                label: if view.playing {
                    words::PAUSE
                } else {
                    words::PLAY
                }
                .to_owned(),
                enabled: view.can_toggle,
                primary: true,
                accent,
                on_press: {
                    let on = on.clone();
                    EventHandler::from(move |()| on.call(MediaAction::Toggle))
                },
            })
            .child(TransportButton {
                icon: next.to_owned(),
                label: if view.seeks {
                    words::FORWARD
                } else {
                    words::NEXT
                }
                .to_owned(),
                enabled: view.can_next,
                primary: false,
                accent,
                on_press: EventHandler::from(move |()| on.call(MediaAction::Next)),
            })
            .child(
                rect()
                    .tw(&tokens, &[w_flex(), flex_row(), justify(Align::End)])
                    .child(time(view.length)),
            );
        rect()
            .component("MediaCard")
            .a11y_role(AccessibilityRole::Group)
            .a11y_alt(format!("{} playback", view.title))
            .tw(
                &tokens,
                &[
                    flex_col(),
                    w_full(),
                    p(space::PAD),
                    gap(S2),
                    bg(Paint::Desk(DeskPaint::Elevated)),
                    rounded_px(RADIUS),
                ],
            )
            .child(title_row)
            .child(seek)
            .child(transport)
    }
}

/// One of the three round buttons of a player: the play button has the accent fill, the others are clear.
#[derive(Clone, PartialEq)]
struct TransportButton {
    icon: String,
    label: String,
    enabled: bool,
    primary: bool,
    accent: Color,
    on_press: EventHandler<()>,
}

impl Component for TransportButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let touch = Interaction::use_interaction();
        let on_press = self.on_press.clone();
        let enabled = self.enabled;
        let light = DeskPaint::Highlight.color(&tokens);
        let face = match (self.primary, touch.pressing(), touch.hovering()) {
            (true, true, _) => mix(self.accent, light, LIGHTEN_PRESSED),
            (true, false, true) => mix(self.accent, light, LIGHTEN_HOVER),
            (true, false, false) => self.accent,
            (false, true, _) => DeskPaint::Pressed.color(&tokens),
            (false, false, true) => DeskPaint::Hover.color(&tokens),
            (false, false, false) => Paint::Transparent.color(&tokens),
        };
        let ink = if self.primary {
            ink_on(self.accent)
        } else if enabled {
            DeskPaint::Text.color(&tokens)
        } else {
            DeskPaint::Muted.color(&tokens)
        };
        let button = rect()
            .component("MediaButton")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .a11y_enabled(enabled)
            .tw(
                &tokens,
                &[
                    w(Dim::Box11),
                    h(Dim::Box11),
                    center(),
                    rounded_px(BUTTON / 2.0),
                    fill(face),
                ],
            )
            .opacity(if enabled { 1.0 } else { 0.4 })
            .child(
                symbolic_icon(self.icon.clone())
                    .size(IconSize::Control)
                    .colour(ink),
            );
        touch.attach(button).maybe(enabled, |button| {
            button.on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                on_press.call(());
            })
        })
    }
}

/// What a notification card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteView {
    pub summary: String,
    pub body: String,
    /// An icon name or an absolute path, or empty for the sender's own.
    pub icon: String,
    /// How long ago, as words, or empty.
    pub age: String,
}

/// The text sizes and the leading of a notification card.
const SUMMARY_PX: f32 = 14.0;
const BODY_PX: f32 = 12.0;
const LEADING: f32 = 1.21;
/// The lines of a card's body.
const NOTE_BODY_LINES: usize = 3;

/// How tall a notification card is: its padding and the summary line, and the body's lines when there is a body.
pub fn note_height(view: &NoteView) -> f32 {
    // The sizes of `DESK_TEXT` (14 px) and `DESK_CAPTION` (12 px) at the desktop's 1.21 leading, as numbers: the height is asked
    // outside a render, where a text style cannot read its size from the tokens.
    let summary = SUMMARY_PX * LEADING;
    let body = if view.body.is_empty() {
        0.0
    } else {
        GAP / 2.0 + BODY_PX * LEADING * NOTE_BODY_LINES as f32
    };
    PAD + summary + body + PAD
}

/// A notification of an app, as the dock's app menu lists it.
pub fn note_card(view: NoteView) -> NoteCard {
    NoteCard { view }
}

/// See [`note_card`].
#[derive(PartialEq)]
pub struct NoteCard {
    view: NoteView,
}

impl Component for NoteCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let height = note_height(view);
        let heading = rect()
            .tw(
                &tokens,
                &[flex_row(), w_full(), items(Align::Center), gap(S2)],
            )
            .maybe(!view.icon.is_empty(), |row| {
                row.child(app_icon(view.icon.clone(), IconSize::Row))
            })
            .child(
                rect().tw(&tokens, &[w_flex()]).child(
                    DESK_TEXT
                        .in_ink(Ink::Desk(DeskPaint::Text))
                        .label(&tokens, view.summary.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            )
            .maybe(!view.age.is_empty(), |row| {
                row.child(DESK_CAPTION.label(&tokens, view.age.clone()).max_lines(1))
            });
        rect()
            .component("NoteCard")
            .a11y_alt(format!("{}. {}", view.summary, view.body))
            .tw(
                &tokens,
                &[
                    flex_col(),
                    w_full(),
                    h_auto(),
                    px(space::PAD),
                    py(space::PAD),
                    bg(Paint::Desk(DeskPaint::Elevated)),
                    rounded_px(RADIUS),
                ],
            )
            .height(Size::px(height))
            .child(heading)
            .maybe(!view.body.is_empty(), |card| {
                card.child(
                    DESK_CAPTION
                        .label(&tokens, view.body.clone())
                        .max_lines(NOTE_BODY_LINES)
                        .text_overflow(TextOverflow::Ellipsis),
                )
            })
    }
}
