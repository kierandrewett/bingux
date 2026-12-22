//! The on-screen display card: `OsdCard.qml`.
//!
//! A card 360 px wide and 100 px tall for hardware-style feedback (volume, microphone,
//! brightness, "this action is unavailable"): a 48 px tile with a symbol, a title with an
//! optional detail line under it, and, for a reading that has a level, the percentage at the
//! right and a bar along the bottom. The card is always one height, with or without a detail
//! line or a bar, so it does not jump between a volume change and a status message.
//!
//! What the card says is derived from the reading's icon name, as the QML does: a name that
//! starts with `audio-` is "Volume", `microphone-` or `audio-input-` is "Microphone",
//! `display-brightness` is "Brightness", `keyboard-brightness` is "Keyboard brightness", a name
//! that contains `muted` adds the detail "Muted", and `action-unavailable-symbolic` says
//! "{label} unavailable". Anything else shows its own label.
//!
//! A reading with a level shows `round(level * 100)` percent, which a level above the maximum
//! shows as it is ("125%"); the bar's fill is the level over the maximum, capped at the full
//! track. A maximum above 1 (an amplified range) draws a 2 px notch in the card's own colour at
//! the normal level. A negative level or maximum is a status with no bar and no number.
//!
//! The card draws no motion of its own for its entrance and exit: they move the whole surface,
//! which a host does on the compositor ([`Desk::POPUP_INITIAL_SCALE`] to 1 and the fade, 160 ms
//! in, 180 ms out). What it repaints is the bar's fill (120 ms, out cubic) and the rolling
//! percentage.

use freya::prelude::*;

use super::count::animated_count;
use super::popup::ChromeDraw;
use super::symbolic::{symbolic_icon, warm_symbolic};
use crate::component::ComponentName;
use crate::motion::use_tween_with;
use crate::style::desktop::{OsdPalette, outlined_frame, space};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::TextStyle;

/// The icon an action the hardware cannot do carries.
const UNAVAILABLE: &str = "action-unavailable-symbolic";

/// The icon that stands in when the reading names none.
const FALLBACK_ICON: &str = "dialog-information-symbolic";

/// The inset of the content from the card's edge, `Theme.osdPadding` (16), less the 1 px the
/// card's outline takes.
const INSET: Space = Space::new(15.0, 15.0);

/// The percentage's text: 20 px, DemiBold, tabular figures (`osdPercentSize`, `OsdCard.qml:155-168`).
/// The tests measure it with the same style the card draws it in.
pub(super) const PERCENT_STYLE: TextStyle = TextStyle {
    size: TextSize::Lead,
    tabular: true,
    ..DESK_TEXT_STRONG
};

/// What an OSD shows: the record the card is drawn from (`OsdState.qml`'s request).
#[derive(Clone, Debug, PartialEq)]
pub struct OsdReading {
    /// The symbolic icon's name. It picks the title (see the module docs).
    pub icon: String,
    /// The control's own name, for a reading whose icon does not give one, and the device a
    /// volume is of ("Speakers").
    pub label: String,
    /// The level, 0 and up, or negative for a status with no level.
    pub level: f64,
    /// The level that fills the bar: 1 for a normal range, more for an amplified one, 0 when
    /// the sender gave none (1 is used), negative for a status with no level.
    pub max_level: f64,
}

impl OsdReading {
    /// A reading of `level` out of `max_level`, named by `icon` and `label`.
    pub fn new(
        icon: impl Into<String>,
        label: impl Into<String>,
        level: f64,
        max_level: f64,
    ) -> Self {
        Self {
            icon: icon.into(),
            label: label.into(),
            level,
            max_level,
        }
    }

    /// A status: an icon and a label, no level.
    pub fn status(icon: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(icon, label, -1.0, -1.0)
    }

    /// Whether the reading has a level (`hasLevel`): the bar and the number show.
    pub fn has_level(&self) -> bool {
        self.max_level >= 0.0 && self.level >= 0.0
    }

    /// Whether the card says that an action is unavailable.
    pub fn unavailable(&self) -> bool {
        self.icon == UNAVAILABLE
    }

    /// Whether the icon says muted: a muted icon is dim and the detail line says "Muted".
    pub fn muted(&self) -> bool {
        self.icon.contains("muted")
    }

    /// The level that fills the bar (`maximum`).
    pub fn maximum(&self) -> f64 {
        if self.max_level > 0.0 {
            self.max_level
        } else {
            1.0
        }
    }

    /// How much of the track is filled, 0 to 1 (`levelFraction`).
    pub fn fraction(&self) -> f64 {
        if self.has_level() {
            (self.level / self.maximum()).min(1.0)
        } else {
            0.0
        }
    }

    /// The percentage shown, `round(max(0, level) * 100)`: not scaled by the maximum.
    pub fn percent(&self) -> i64 {
        if self.has_level() {
            (self.level.max(0.0) * 100.0).round() as i64
        } else {
            0
        }
    }

    /// The title (`labelFor`).
    pub fn title(&self) -> String {
        if self.unavailable() {
            return if self.label.is_empty() {
                crate::tr!("ui-osd-action-unavailable")
            } else {
                crate::tr!("ui-osd-unavailable", action = self.label.clone())
            };
        }
        let icon = self.icon.as_str();
        if icon.starts_with("microphone-") || icon.starts_with("audio-input-") {
            crate::tr!("ui-osd-microphone")
        } else if icon.starts_with("audio-") {
            crate::tr!("ui-osd-volume")
        } else if icon.starts_with("display-brightness") {
            crate::tr!("ui-osd-brightness")
        } else if icon.starts_with("keyboard-brightness") {
            crate::tr!("ui-osd-keyboard-brightness")
        } else if self.label.is_empty() {
            crate::tr!("ui-osd-system-control")
        } else {
            self.label.clone()
        }
    }

    /// The line under the title (`detailFor`), empty for none.
    pub fn detail(&self) -> String {
        if self.unavailable() {
            return String::new();
        }
        if self.muted() {
            return crate::tr!("ui-osd-muted");
        }
        let title = self.title();
        if self.label == title {
            String::new()
        } else {
            self.label.clone()
        }
    }

    /// The name a screen reader says: the title and the percentage (`Accessible.name`).
    pub fn spoken(&self) -> String {
        if self.has_level() {
            format!("{} {}", self.title(), percent_text(self.percent()))
        } else {
            self.title()
        }
    }
}

/// `99%`: the percentage as the card writes it.
fn percent_text(value: i64) -> String {
    crate::tr!("ui-osd-percent", value = value)
}

/// The tint of the card's icon: dim for a muted or unavailable reading, the accent for a live one.
fn icon_colour(reading: &OsdReading, palette: &OsdPalette) -> Color {
    if reading.unavailable() || reading.muted() {
        palette.muted
    } else {
        palette.accent
    }
}

/// The icons the desktop's own senders ask a card for (the audio service's, `osd::show` of brightness and of an action the
/// hardware cannot do), by the names they send.
const SENT_ICONS: [&str; 13] = [
    "audio-volume-muted-symbolic",
    "audio-volume-low-symbolic",
    "audio-volume-medium-symbolic",
    "audio-volume-high-symbolic",
    "audio-volume-overamplified-symbolic",
    "microphone-sensitivity-muted-symbolic",
    "microphone-sensitivity-low-symbolic",
    "microphone-sensitivity-medium-symbolic",
    "microphone-sensitivity-high-symbolic",
    "display-brightness-symbolic",
    "keyboard-brightness-symbolic",
    UNAVAILABLE,
    FALLBACK_ICON,
];

/// What a card draws before its first reading: nothing, while it rasterises the icons of [`SENT_ICONS`] in the tints the card draws
/// them in. The first card then finds its icon in the cache and is whole in its first frame; without it the icon is made on a worker
/// after the card is up and the card is a frame or several without its picture.
pub fn osd_idle() -> OsdIdle {
    OsdIdle
}

/// See [`osd_idle`].
#[derive(Clone, PartialEq)]
pub struct OsdIdle;

impl Component for OsdIdle {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = OsdPalette::desktop(&tokens);
        for name in SENT_ICONS {
            let reading = OsdReading::status(name, "");
            warm_symbolic(name, IconSize::Large.px(), icon_colour(&reading, &palette));
        }
        rect()
    }
}

/// An OSD card showing `reading`, drawn in the desktop palette at 360 px.
pub fn osd_card(reading: OsdReading) -> OsdCard {
    OsdCard {
        reading,
        palette: None,
        width: None,
        draw: ChromeDraw::Tree,
        animate_level: true,
    }
}

/// See [`osd_card`].
#[derive(Clone, PartialEq)]
pub struct OsdCard {
    reading: OsdReading,
    palette: Option<OsdPalette>,
    width: Option<f32>,
    draw: ChromeDraw,
    animate_level: bool,
}

impl OsdCard {
    /// The colours: [`OsdPalette::desktop`] by default, [`OsdPalette::session`] on the lock
    /// screen.
    pub fn palette(mut self, palette: OsdPalette) -> Self {
        self.palette = Some(palette);
        self
    }

    /// The card's width when less than [`Dim::DeskOsd`] is free (`availableWidth`): at most
    /// 360 px.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(0.0));
        self
    }

    /// Who draws the corners and the two outlines: the tree ([`ChromeDraw::Tree`], the
    /// default) or the host as node effects ([`ChromeDraw::Host`]), which keeps the buffer
    /// tight to the card.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// Whether a change of level slides the bar's fill (the default) or sets it at once. The
    /// QML slides it only while the card is on show: a card that appears, or is fading out,
    /// sets it.
    pub fn animate_level(mut self, animate: bool) -> Self {
        self.animate_level = animate;
        self
    }
}

impl Component for OsdCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = self.palette.unwrap_or_else(|| OsdPalette::desktop(&tokens));
        let reading = &self.reading;
        let has_level = reading.has_level();

        let motion = DeskMotion::OsdLevel;
        let level = use_tween_with(
            reading.fraction() as f32,
            reading.fraction() as f32,
            if self.animate_level {
                motion.duration(&tokens)
            } else {
                0
            },
            motion.curve().function(),
        );

        let icon_colour = icon_colour(reading, &palette);
        let icon_name = if reading.icon.is_empty() {
            FALLBACK_ICON.to_owned()
        } else {
            reading.icon.clone()
        };
        let tile = rect()
            .tw(
                &tokens,
                &[
                    w(Dim::Box12),
                    h(Dim::Box12),
                    rounded(Radius::Inner),
                    fill(palette.tile),
                    center(),
                ],
            )
            .child(
                symbolic_icon(icon_name)
                    .size(IconSize::Large)
                    .colour(icon_colour),
            );

        let detail = reading.detail();
        // The text takes what the tile and the percentage leave (`Layout.fillWidth`): a `w_flex`
        // child shares the room only under a parent that `grow_children`, so the row says so.
        let text = rect()
            .tw(
                &tokens,
                &[w_flex(), flex_col(), justify(Align::Center), gap(S1)],
            )
            .child(
                DESK_HEADING
                    .label_filled(&tokens, reading.title(), palette.ink)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
            .maybe_child((!detail.is_empty()).then(|| {
                DESK_CAPTION
                    .label_filled(&tokens, detail, palette.muted)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
            }));

        let row = rect()
            .tw(
                &tokens,
                &[
                    w_full(),
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(space::PAD),
                ],
            )
            .child(tile)
            .child(text)
            .maybe_child(has_level.then(|| {
                animated_count(reading.percent())
                    .style(PERCENT_STYLE)
                    .format(percent_text)
                    .step_values(false)
                    .colour(palette.ink)
            }));

        let track_width =
            self.width.unwrap_or_else(|| Dim::DeskOsd.px()) - 2.0 * space::POPUP_PAD.fixed_px();
        let maximum = reading.maximum();
        let bar = has_level.then(|| {
            let notch = (maximum > 1.0).then(|| {
                rect()
                    .position(
                        Position::new_absolute()
                            .top(0.0)
                            .left((track_width as f64 / maximum) as f32),
                    )
                    .tw(
                        &tokens,
                        &[
                            w(Dim::Indicator),
                            h(Dim::SliderTrackActive),
                            fill(palette.surface),
                        ],
                    )
            });
            rect()
                .tw(
                    &tokens,
                    &[
                        w_full(),
                        h(Dim::SliderTrackActive),
                        rounded(Radius::Mark),
                        fill(palette.track),
                    ],
                )
                .child(
                    rect()
                        .width(Size::percent((level * 100.0).clamp(0.0, 100.0)))
                        .tw(
                            &tokens,
                            &[h_full(), rounded(Radius::Mark), fill(palette.accent)],
                        ),
                )
                .maybe_child(notch)
        });

        let content = rect()
            .tw(
                &tokens,
                &[
                    w_full(),
                    h_full(),
                    px(INSET),
                    flex_col(),
                    justify(Align::Center),
                    gap(space::PAD),
                ],
            )
            .child(row)
            .maybe_child(bar);

        // The fill sits 1 px inside the frame so the outline's ring is all that is there: it
        // blends over what is behind the card, as the QML's border does. A host that draws the
        // outlines as node effects gets that ring clear.
        let surface = rect()
            .tw(
                &tokens,
                &[w_full(), h_full(), clip(), fill(palette.surface)],
            )
            .child(content);
        let frame = rect()
            .component("OsdCard")
            .tw(&tokens, &[p(space::EDGE)])
            .height(Size::px(Desk::OSD_HEIGHT))
            .a11y_role(AccessibilityRole::Status)
            .a11y_alt(reading.spoken());
        let frame = match self.width {
            Some(width) => frame.width(Size::px(width)),
            None => frame.tw(&tokens, &[w(Dim::DeskOsd)]),
        };
        match self.draw {
            ChromeDraw::Tree => outlined_frame(
                frame,
                Desk::SHELL_RADIUS,
                palette.outline,
                palette.outer_outline,
            )
            .child(surface.tw(
                &tokens,
                &[rounded_by(Radius::Tile, -space::EDGE.fixed_px())],
            )),
            ChromeDraw::Host => frame.child(surface),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(level: f64) -> OsdReading {
        OsdReading::new("audio-volume-high-symbolic", "Speakers", level, 1.0)
    }

    #[test]
    fn a_volume_is_a_title_a_device_and_a_percentage() {
        let reading = volume(0.63);
        assert_eq!(reading.title(), "Volume");
        assert_eq!(reading.detail(), "Speakers");
        assert_eq!(reading.percent(), 63);
        assert!((reading.fraction() - 0.63).abs() < 1e-9);
        assert_eq!(reading.spoken(), "Volume 63%");
    }

    #[test]
    fn a_muted_icon_says_muted_and_dims() {
        let reading = OsdReading::new("audio-volume-muted-symbolic", "Speakers", 0.0, 1.0);
        assert!(reading.muted());
        assert_eq!(reading.detail(), "Muted");
        assert_eq!(reading.percent(), 0);
        assert_eq!(reading.fraction(), 0.0);
    }

    #[test]
    fn a_microphone_has_no_detail_without_a_label() {
        let reading = OsdReading::new("microphone-sensitivity-high-symbolic", "", 0.63, 1.0);
        assert_eq!(reading.title(), "Microphone");
        assert_eq!(reading.detail(), "");
        let input = OsdReading::new("audio-input-microphone-symbolic", "", 0.5, 1.0);
        assert_eq!(input.title(), "Microphone");
    }

    #[test]
    fn a_status_has_no_level_and_keeps_its_title() {
        let reading = OsdReading::status("display-brightness-symbolic", "");
        assert!(!reading.has_level());
        assert_eq!(reading.title(), "Brightness");
        assert_eq!(reading.percent(), 0);
        assert_eq!(reading.spoken(), "Brightness");
        let keyboard = OsdReading::status("keyboard-brightness-symbolic", "");
        assert_eq!(keyboard.title(), "Keyboard brightness");
    }

    #[test]
    fn an_amplified_level_shows_its_percentage_and_fills_the_track() {
        let reading = OsdReading::new("audio-volume-overamplified-symbolic", "Speakers", 1.25, 1.5);
        assert_eq!(reading.percent(), 125);
        assert!((reading.fraction() - 1.25 / 1.5).abs() < 1e-9);
        let over = OsdReading::new("audio-volume-high-symbolic", "", 1.5, 1.0);
        assert_eq!(over.fraction(), 1.0);
        assert_eq!(over.percent(), 150);
    }

    #[test]
    fn a_maximum_of_zero_counts_as_one() {
        let reading = OsdReading::new("display-brightness-symbolic", "", 0.72, 0.0);
        assert!(reading.has_level());
        assert_eq!(reading.maximum(), 1.0);
        assert_eq!(reading.percent(), 72);
    }

    #[test]
    fn an_unavailable_action_names_the_control() {
        let named = OsdReading::status("action-unavailable-symbolic", "Brightness");
        assert!(named.unavailable());
        assert_eq!(named.title(), "Brightness unavailable");
        assert_eq!(named.detail(), "");
        let bare = OsdReading::status("action-unavailable-symbolic", "");
        assert_eq!(bare.title(), "Action unavailable");
    }

    #[test]
    fn another_icon_shows_its_own_label() {
        let reading = OsdReading::status("touchpad-disabled-symbolic", "Touchpad off");
        assert_eq!(reading.title(), "Touchpad off");
        assert_eq!(reading.detail(), "");
        let bare = OsdReading::status("touchpad-disabled-symbolic", "");
        assert_eq!(bare.title(), "System control");
    }
}
