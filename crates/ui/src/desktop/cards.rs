//! The player card of the dock's app menu: a media player's controls (`MediaControls.qml`) on the menu's raised card colour.
//!
//! It is drawn from what a host reads and reports what the person did as a message; it has no player, so a test and the
//! taxonomy show every state. The card is whole-width content of a menu ([`desk_menu_content`](super::desk_menu_content)):
//! [`MEDIA_HEIGHT`] says how tall it is. A notification of the same menu is [`NotificationCard`](super::NotificationCard)
//! in its menu form, [`menu_card_height`](super::menu_card_height) tall.

use freya::prelude::*;

use crate::component::ComponentName;

use super::accent::icon_accent;
use super::marquee::marquee_text;
use super::slider::seek_slider;
use super::symbolic::symbolic_icon;
use crate::style::desktop::{DESK_CAPTION, DESK_HEADING, space};
use crate::style::*;
use crate::surface::{Interaction, ink_on, mix, use_tokens};

/// The corner radius of a card inside a menu: `Theme.menuWidgetRadius`, the menu's 20 less its 8 px inset (`insetRadius(20, 8)`).
const RADIUS: f32 = 12.0;
/// The album art of a player (`smallArtSize`: twice the control height, `Dim::Box16`).
const ART: f32 = 64.0;
/// The seek bar's height (`Theme.sliderControlHeight`, `Dim::Box9`).
const SEEK: f32 = 36.0;
/// A transport button (`MediaButton`: the control height and a gap, `Dim::Box10`) is a circle this wide.
const BUTTON: f32 = 40.0;
/// How far a transport button's fill is lightened while the pointer is on it and while it is down (`accentHover`, `accentPressed`).
const LIGHTEN_HOVER: f32 = 0.16;
const LIGHTEN_PRESSED: f32 = 0.08;
/// The gap between rows of a card and the card's padding (`Theme.gap`, `Theme.padding`).
const GAP: f32 = 8.0;
const PAD: f32 = 12.0;

/// How tall a player's card is: its padding, the title row, the seek bar and the transport row, a gap apart.
pub const MEDIA_HEIGHT: f32 = PAD + ART + GAP + SEEK + GAP + BUTTON + PAD;
/// The width of a card in the dock's app menu: the menu's 320 less its 8 px of padding on each side (`DockAppMenu.qml:36,39`).
pub const MENU_CARD_WIDTH: f32 = 304.0;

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
    /// The seek bar was taken (`true`) or let go (`false`): while it is held the host leaves its position alone
    /// (`seek.pressed`).
    Scrub(bool),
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

/// A media player's card, in the desktop's accent until [`MediaCard::icon`] or [`MediaCard::accent`] says another.
pub fn media_card(view: MediaView, on_action: impl Into<EventHandler<MediaAction>>) -> MediaCard {
    MediaCard {
        view,
        accent: None,
        icon: None,
        on_action: on_action.into(),
    }
}

/// See [`media_card`].
#[derive(PartialEq)]
pub struct MediaCard {
    view: MediaView,
    accent: Option<Color>,
    icon: Option<String>,
    on_action: EventHandler<MediaAction>,
}

impl MediaCard {
    /// The fill of the play button and the seek bar, as a colour: it wins over [`MediaCard::icon`].
    pub fn accent(mut self, accent: Color) -> Self {
        self.accent = Some(accent);
        self
    }

    /// The card takes its colours from the icon `name` of the application it is shown for (`accent: appIcon.accentColor`
    /// in `DockAppMenu.qml`).
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }
}

impl Component for MediaCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let desktop = Paint::Accent.color(&tokens);
        let accent = self.accent.unwrap_or_else(|| match &self.icon {
            Some(name) => icon_accent(name, DeskPaint::Elevated.color(&tokens), desktop).color,
            None => desktop,
        });
        let has_time = view.length > 0.0;
        let art: Element = if view.art.is_empty() {
            rect()
                .tw(&tokens, &[w(Dim::Box16), h(Dim::Box16), center()])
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
                    w(Dim::Box16),
                    h(Dim::Box16),
                    bg(Paint::Desk(DeskPaint::Bar)),
                    rounded_px(RADIUS - 4.0),
                    clip(),
                ],
            )
            .child(art);
        // The two lines are one column, centred on the art's height with `Theme.spaceSmall` between them (`MediaControls.qml:312-
        // 314`: a `ColumnLayout` in the title row, whose height is the art's): the column is as tall as the row, or `justify`
        // would have no room to centre in and the lines would sit at the top.
        let text = rect()
            .tw(
                &tokens,
                &[
                    flex_col(),
                    w_flex(),
                    h_full(),
                    justify(Align::Center),
                    gap(S1),
                ],
            )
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
            .tw(&tokens, &[flex_row(), w_full(), h(Dim::Box16), gap(S4)])
            .child(art)
            .child(text);
        let on_seek = self.on_action.clone();
        let on_hold = self.on_action.clone();
        let seek = rect()
            .tw(&tokens, &[w_full(), h(Dim::Box9)])
            .maybe(has_time, |row| {
                row.child(
                    seek_slider(view.position, move |position: f64| {
                        on_seek.call(MediaAction::Seek(position));
                    })
                    .range(0.0, view.length)
                    .step(1.0)
                    .enabled(view.can_seek)
                    .accent_colour(accent)
                    .on_hold(move |held: bool| on_hold.call(MediaAction::Scrub(held)))
                    .wheel(
                        super::slider::MEDIA_SEEK_WHEEL,
                        super::slider::MEDIA_SEEK_SECONDS,
                    )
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
        // The buttons are centred in the row, between two equal columns (`MediaControls.qml:446-556`); the times lie over the row's two
        // ends, so the buttons keep the middle however long the times are.
        let times = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .interactive(false)
            .tw(
                &tokens,
                &[
                    flex_row(),
                    w_full(),
                    h(Dim::Box10),
                    items(Align::Center),
                    justify(Align::Between),
                ],
            )
            .child(rect().tw(&tokens, &[pl(S1)]).child(time(view.position)))
            .child(time(view.length));
        let transport = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    w_full(),
                    h(Dim::Box10),
                    items(Align::Center),
                    justify(Align::Center),
                    gap(S2),
                ],
            )
            .child(times)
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
            });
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
                    w(Dim::Box10),
                    h(Dim::Box10),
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
