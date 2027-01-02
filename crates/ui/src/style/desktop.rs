//! The desktop tokens: the glass surfaces and the compact density of the Bingux shell
//! (the top bar, popups, tooltips, notifications, the dock), as general tokens an app can use
//! too. An app that wants the bar's 32 px controls or a translucent card names these; the
//! shell's components in [`crate::desktop`] are built from nothing else.
//!
//! Every value is read from `shell/bingux/Theme.qml`, and each doc comment cites the line.
//! Where an app token already equals a shell value at the regular density the shell reuses
//! it (`Radius::Control` is `Theme.radius`, `Dim::SwitchWidth` is `ControlSwitch.qml`'s
//! 36 px); where the two differ this module adds a named token and the app's look does not
//! change. The desktop is always laid out at the regular size class: wrap its trees in
//! [`crate::desktop::desktop_scope`], which pins it, so a touch on a laptop screen does not
//! grow the bar.
//!
//! # Colour
//!
//! [`DeskPaint`] is the colour of a shell surface or mark. `Theme.qml` defines one set of surfaces,
//! the dark one, over a translucent backdrop with an optional flat palette for software rendering
//! (`flatSurfaces`, `surfaceColor()`). Its colour scheme (`gnomeColorScheme`) changes the accent
//! and nothing else: `accentColorFor` is the GNOME accent as is, and lifted 22 % towards white
//! under `prefer-dark`. So:
//!
//! - **The surfaces** are the shell's own in every GNOME colour scheme: every number below is
//!   `Theme.qml`'s. There is no light desktop.
//! - **The accent** follows the scheme the way `accentColorFor` does: [`Tokens::desktop`] gives it,
//!   and [`crate::desktop::desktop_scope`] provides those tokens to a desktop tree.
//! - **Flat** is [`Tokens::reduce_transparency`]: each translucent fill is composed over the
//!   opaque backdrop `Theme.qml` names for it (`flatten(foreground, backdrop)`), so the surface
//!   is opaque and carries no shadow. The QML turns motion off in the same mode
//!   (`reducedMotion: env || softwareRendering`): [`Tokens::flat_desktop`] sets both.
//!
//! [`DeskPaint::color`] reads the surfaces from nothing but the flat palette and increase
//! contrast, so it gives the same colour under a light window's tokens; only the accent it reads
//! (`Selection`, `CaptureHighlight`) needs the tokens of [`Tokens::desktop`].
//!
//! # Time
//!
//! [`DeskMotion`] names every duration of `Theme.qml` with its curve. The shell animates
//! almost everything along `Easing.OutCubic`; a Qt `NumberAnimation` or `ColorAnimation` that
//! names no easing is linear, and those are [`Curve::Linear`] here, not a guess. Reduced
//! motion makes every duration 0 ([`DeskMotion::duration`]).

use freya::prelude::*;

use super::{Space, TextSize};
use crate::surface::over;
use crate::theme::{Tokens, rgba};
use crate::typography::{Ink, Leading, TextStyle};

/// The desktop's own spaces, fixed at every density (`Theme.qml:152-156, 163-173, 204-206`).
/// An app space that is the same at both classes is reused instead (`S1` is `spaceSmall`,
/// `S2` is `gap`).
pub mod space {
    use super::Space;

    /// `Theme.padding`, the padding of a panel row and of a control row: 12 px.
    pub const PAD: Space = Space::new(12.0, 12.0);
    /// `Theme.popupPadding`, a popup card's inset: 16 px.
    pub const POPUP_PAD: Space = Space::new(16.0, 16.0);
    /// `Theme.paddingLarge`: 20 px.
    pub const PAD_LARGE: Space = Space::new(20.0, 20.0);
    /// The side padding of a cell and of a heading of the desktop table (`DataTable.qml`): 6 px.
    pub const TABLE_PAD: Space = Space::new(6.0, 6.0);
    /// `Theme.barControlPadding`, the side padding of a bar control: 6 px.
    pub const BAR_PAD: Space = Space::new(6.0, 6.0);
    /// `Theme.barPrimaryPadding`, the side padding of the clock, the metrics and the controls pill: 16 px.
    pub const BAR_PRIMARY_PAD: Space = Space::new(16.0, 16.0);
    /// `Theme.activityIndicatorPadding`: 12 px.
    pub const ACTIVITY_PAD: Space = Space::new(12.0, 12.0);
    /// `Theme.barControlInset`, how far a control's face is inset from its 32 px target: 3 px.
    pub const BAR_INSET: Space = Space::new(3.0, 3.0);
    /// `Theme.barControlGap`, the gap between bar controls: 2 px.
    pub const BAR_GAP: Space = Space::new(2.0, 2.0);
    /// The 1 px a popup card's outline takes at its edge, round the fill.
    pub const EDGE: Space = Space::new(1.0, 1.0);
    /// The gap between a row's or a card's title and the line of text under it (`spacing: 1` in `ControlRow.qml` and
    /// `MediaControls.qml`): 1 px.
    pub const TEXT_GAP: Space = Space::new(1.0, 1.0);
    /// `Theme.tooltipHorizontalPadding`: 12 px.
    pub const TIP_X: Space = Space::new(12.0, 12.0);
    /// `Theme.tooltipVerticalPadding`: 10 px.
    pub const TIP_Y: Space = Space::new(10.0, 10.0);
    /// `Theme.tooltipRowSpacing` and the gap of a tooltip's column: 6 px.
    pub const TIP_GAP: Space = Space::new(6.0, 6.0);
    /// `Theme.compactTilePadding`: 12 px.
    pub const TILE_COMPACT_PAD: Space = Space::new(12.0, 12.0);
    /// `Theme.controlTilePadding`: 16 px.
    pub const TILE_PAD: Space = Space::new(16.0, 16.0);
    /// A control row's gap between its glyph and its text (`ControlRow.qml:154`): 10 px.
    pub const ROW_GAP: Space = Space::new(10.0, 10.0);
    /// The gap of a processor core's cell (`ProcessorDetails.qml`, the header over the graph): 3 px.
    pub const CORE_GAP: Space = Space::new(3.0, 3.0);
    /// The gap of a storage reading over its meter (`HardwareDetails.qml`): 5 px.
    pub const READING_GAP: Space = Space::new(5.0, 5.0);
    /// The gap of a usage graph's parts (`SystemPerformance.qml`, `UsageGraph`): 6 px.
    pub const GRAPH_GAP: Space = Space::new(6.0, 6.0);
    /// The gap of the lists of readings and details in the metrics popup (`HardwareDetails.qml`, `ProcessorDetails.qml`): 10 px.
    pub const LIST_GAP: Space = Space::new(10.0, 10.0);
    /// The gap of the processor block's parts (`ProcessorDetails.qml`): 14 px.
    pub const BLOCK_GAP: Space = Space::new(14.0, 14.0);
}

/// The popup card's dimensions the host needs, as data (`ShellPopup.qml`, `Theme.qml`).
/// An associated constant is not an export of its own: this one type names them all.
pub struct Desk;

impl Desk {
    /// The corner radius of a shell card, `Theme.cardRadius` (20).
    pub const CARD_RADIUS: f32 = 20.0;
    /// `Theme.shellRadius`, the join of the bar and the screen: `cardRadius + 4` (24).
    pub const SHELL_RADIUS: f32 = 24.0;
    /// `Theme.tooltipRadius` (12).
    pub const TOOLTIP_RADIUS: f32 = 12.0;
    /// `Theme.notificationRadius` (16).
    pub const NOTIFICATION_RADIUS: f32 = 16.0;
    /// The scale a popup card opens from, `Theme.popupInitialScale` (0.9).
    pub const POPUP_INITIAL_SCALE: f32 = 0.9;
    /// The scale a tooltip opens from and closes to, `Theme.tooltipHiddenScale` (0.96).
    pub const TOOLTIP_HIDDEN_SCALE: f32 = 0.96;
    /// How long the pointer rests before a tooltip shows, `Theme.tooltipDelay` (500 ms), when
    /// no tooltip is open or was a second ago.
    pub const TOOLTIP_DELAY_MS: u64 = 500;
    /// How long after a tooltip hides the next one opens at once, `Theme.tooltipCooldown`.
    pub const TOOLTIP_COOLDOWN_MS: u64 = 1000;
    /// How long a tooltip stays up with the pointer still on its control, `ShellTooltip.timeout`.
    pub const TOOLTIP_TIMEOUT_MS: u64 = 8000;
    /// The press scale of a bar icon button (`IconButton.qml:39`).
    pub const PRESS_SCALE: f32 = 0.88;
    /// The entrance opacity of a notification, `Theme.notificationEntranceOpacity` (0.65);
    /// 1 under reduced motion.
    pub const NOTIFICATION_ENTRANCE_OPACITY: f32 = 0.65;
    /// How far a notification is swiped to dismiss, `Theme.notificationDismissDistance` (48).
    pub const NOTIFICATION_DISMISS_DISTANCE: f32 = 48.0;
    /// How long a dock audio badge stays after sound stops, `Theme.audioBadgeFadeOut` (2 s).
    pub const AUDIO_BADGE_FADE_MS: u64 = 2000;
    /// How long an app launch shows its feedback before giving up, `Theme.launchTimeout`.
    pub const LAUNCH_TIMEOUT_MS: u64 = 3000;
    /// The same for a dock launch, `Theme.dockLaunchTimeout`.
    pub const DOCK_LAUNCH_TIMEOUT_MS: u64 = 20000;
    /// The usage colour switches to warning at this percent, `Theme.usageColor` (80).
    pub const USAGE_WARNING: f64 = 80.0;
    /// ... and to danger at this one (95).
    pub const USAGE_DANGER: f64 = 95.0;
    /// The dock's padding, `Theme.dockPadding`: `padding - spaceSmall` (8).
    pub const DOCK_PADDING: f32 = 8.0;
    /// The OSD card's height, `Theme.osdHeight`: its padding twice, the glyph tile, the gap
    /// and the level bar (16 * 2 + 48 + 12 + 8).
    pub const OSD_HEIGHT: f32 = 100.0;
}

/// One layer of a shadow, as `PopupShadow.qml` lists them: offset, blur radius and spread in
/// px, and the black's opacity. A host turns the list into node effects; a tree draws it with
/// [`crate::desktop::PopupChrome::shadows`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLayer {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub opacity: f32,
}

/// The three layers of a popup card's shadow, `PopupShadow.qml:11-34`. Flat surfaces have none.
pub const POPUP_SHADOW: [ShadowLayer; 3] = [
    ShadowLayer {
        x: 0.0,
        y: 18.0,
        blur: 64.0,
        spread: 8.0,
        opacity: 0.38,
    },
    ShadowLayer {
        x: 0.0,
        y: 8.0,
        blur: 24.0,
        spread: 2.0,
        opacity: 0.26,
    },
    ShadowLayer {
        x: 0.0,
        y: 2.0,
        blur: 6.0,
        spread: 0.0,
        opacity: 0.32,
    },
];

/// The soft drop shadow under the content of a bar control (`Pill.qml:39-46`): a
/// `MultiEffect` of `shadowBlur: 0.28` (of its 32 px maximum) and `shadowVerticalOffset: 1.2`,
/// in [`DeskPaint::ContentShadow`]. Flat surfaces have none.
pub const CONTENT_SHADOW: ShadowLayer = ShadowLayer {
    x: 0.0,
    y: 1.2,
    blur: 0.28 * 32.0,
    spread: 0.0,
    opacity: 1.0,
};

/// The drop shadow under a notification card: `NotificationStack.qml:542-549`, a `MultiEffect` of `shadowOpacity: 0.22`,
/// `shadowBlur: 0.5` of a 12 px `blurMax` and `shadowVerticalOffset: 3`. Qt draws that mostly as the card's own shape moved
/// down (the first levels of its blur pyramid carry most of the weight at this blur) with a short soft fringe, which no
/// Gaussian with the QML's numbers draws. The numbers here are those of one Gaussian shadow (`blur` is twice its sigma, as the
/// tree's shadows take it; `spread` moves the edge where it is half dark), fitted to the reference capture of a toast over a
/// gradient together on its three sides: below the card the picture is 39 % darker in the row under it and 35, 16, 8, 4, 2
/// and 1 % darker in each row after, beside it 3.5 and 1 %, and above it there is none (the host's test of the conversion
/// holds the rows). The fit is within 4 points of each of them. Flat surfaces have none.
pub const NOTIFICATION_SHADOW: ShadowLayer = ShadowLayer {
    x: 0.0,
    y: 3.0,
    blur: 2.66,
    spread: -0.75,
    opacity: 0.45,
};

/// The drop shadow of a docked app icon, as `MultiEffect { shadowEnabled, shadowBlur: 0.28, shadowVerticalOffset: 1.2, shadowColor:
/// Theme.contentShadow }` draws it (`AppIcon.qml:33-39`): [`DeskPaint::ContentShadow`]'s black at 34 %, 1.2 px down. Qt does not
/// blur it with one Gaussian: the shadow is the icon's alpha mixed from the unblurred picture and three progressively blurred
/// copies of it, in weights set by `shadowBlur`, and of that mix 32 % is the shape as it is and the rest is close to a Gaussian of
/// 2.56 px. The derivation, with Qt's source, is in `design/surfaces/dock.md`.
pub const ICON_SHADOW: SilhouetteShadow = SilhouetteShadow {
    x: 0.0,
    y: 1.2,
    sigma: 2.56,
    sharp: 0.3197,
    colour: Color::from_argb(87, 0, 0, 0),
};

/// A curve a motion runs along. `Theme.qml`'s are `Easing.OutCubic`, and `Easing.Linear` for
/// a `NumberAnimation` that names none (Qt's default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// `Easing.OutCubic`: `1 - (1 - t)^3`.
    OutCubic,
    /// `Easing.Linear`.
    Linear,
}

impl Curve {
    /// Progress from 0 to 1 along the curve at time `t` (0 to 1).
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::OutCubic => 1.0 - (1.0 - t).powi(3),
            Curve::Linear => t,
        }
    }

    /// The animation function that runs it (see [`crate::motion::use_tween_curve`]).
    pub(crate) fn function(self) -> freya::animation::Function {
        match self {
            Curve::OutCubic => freya::animation::Function::Cubic,
            Curve::Linear => freya::animation::Function::Linear,
        }
    }
}

/// Every named duration of `Theme.qml` and of the primitives in this module's family, in
/// milliseconds, with its curve. [`DeskMotion::duration`] gives 0 under reduced motion, as
/// `Theme.reducedMotion` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeskMotion {
    /// A popup card opens: fade and scale from [`Desk::POPUP_INITIAL_SCALE`]
    /// (`Theme.popupOpenMotion`, 160, out cubic).
    PopupOpen,
    /// A popup card closes: a fade (`Theme.popupCloseMotion`, 120, out cubic).
    PopupClose,
    /// A tooltip fades and scales in or out (`Theme.tooltipMotion`, 160, out cubic).
    Tooltip,
    /// A menu's page slides in over the card when a submenu opens or closes
    /// (`TrayMenu.qml:193-200`, 160, out cubic).
    PageSlide,
    /// An app menu grows or shrinks as rows come and go (`DockAppMenu.qml:55-61`, `popupHeight` and `popupWidth`, 240, out
    /// cubic).
    MenuResize,
    /// The common short state change: a slider's track and thumb, a row's chevron
    /// (`Theme.motion`, 120, out cubic where it names one, linear for opacity and colour).
    Quick,
    /// A bar indicator appears or goes (`Theme.statusIndicatorMotion`, 180).
    StatusIndicator,
    /// A notification slides in (`Theme.notificationMotion`, 420).
    NotificationEnter,
    /// A notification group expands (`Theme.notificationGroupMotion`, 260).
    NotificationGroup,
    /// The notification stack re-flows (`Theme.notificationStackMotion`, 320).
    NotificationStack,
    /// Album art cross-fades (`Theme.mediaArtMotion`, 220).
    MediaArt,
    /// A media action changes (`Theme.mediaActionMotion`, 180).
    MediaAction,
    /// The OSD card closes (`Theme.osdCloseMotion`, 180).
    OsdClose,
    /// The OSD level bar moves (`Theme.osdLevelMotion`, 120).
    OsdLevel,
    /// The calendar fades its parts (`Theme.calendarMotion`, 180).
    CalendarFade,
    /// The calendar turns a page (`Theme.calendarPageMotion`, 240).
    CalendarPage,
    /// The search card opens (`Theme.searchMotion`, 90).
    SearchOpen,
    /// The search card closes (`Theme.searchExitMotion`, 65).
    SearchClose,
    /// The icon of an activated launcher row grows to four times its size and fades (`SearchLaunchEffect.qml:63-82`, 260).
    LaunchEffect,
    /// The selection chevron of a launcher row slides in (`SearchResult.qml:438`, 230).
    SearchEntrance,
    /// The preview pane fades (`Theme.previewMotion`, 180).
    PreviewFade,
    /// The preview opens (`Theme.previewOpenMotion`, 200).
    PreviewOpen,
    /// The preview closes (`Theme.previewCloseMotion`, 150).
    PreviewClose,
    /// The lock screen's clock and account slide in (`Theme.sessionEnterMotion`, 420).
    SessionEnter,
    /// ... and fade out before the desktop takes over (`Theme.sessionExitMotion`, 360).
    SessionExit,
    /// The login screen cross-fades a wallpaper and a tint to the next account's (`AuthTheme.fadeMotion`, 320).
    SessionFade,
    /// The startup progress fill eases to a new value (`AuthProgress.qml:99-104`, 280, out cubic).
    SessionProgress,
    /// A bar icon button shrinks to [`Desk::PRESS_SCALE`] while down (`IconButton.qml:39`, 80).
    Press,
    /// A switch's thumb travels (`ControlSwitch.qml:49`, 100).
    SwitchTravel,
    /// A switch's thumb widens while pressed (`ControlSwitch.qml:42`, 80).
    SwitchWidth,
    /// A digit of a rolling number slides (`RollingNumber.qml`, 140).
    Roll,
    /// The emoji grid brings the chosen row into view (`EmojiPicker.qml:309-333`, `gridScroll`, 140).
    GridScroll,
    /// A capture marker turns to the accent, the edge line of its handle shows, and the toolbar dims while a region is
    /// dragged (`CaptureRegionMarker.qml:14-18`, `CaptureTool.qml:926-931,1065-1075`, 100).
    CaptureMarker,
    /// The capture toolbar swaps its pages (`CaptureTool.qml:1090-1095`, 160).
    CapturePage,
    /// The capture toolbar grows to the settings page and back (`CaptureTool.qml:1096-1107`, 180).
    CaptureResize,
    /// A marquee waits before it scrolls (`MarqueeText.qml:39`, 500).
    MarqueeDwell,
    /// A marquee rests at the end of a pass (`MarqueeText.qml:62`, 800).
    MarqueeRest,
}

impl DeskMotion {
    /// The duration in milliseconds, before reduced motion.
    pub const fn ms(self) -> u64 {
        match self {
            DeskMotion::PopupOpen
            | DeskMotion::Tooltip
            | DeskMotion::PageSlide
            | DeskMotion::CapturePage => 160,
            DeskMotion::PopupClose | DeskMotion::Quick | DeskMotion::OsdLevel => 120,
            DeskMotion::StatusIndicator
            | DeskMotion::MediaAction
            | DeskMotion::OsdClose
            | DeskMotion::CalendarFade
            | DeskMotion::PreviewFade
            | DeskMotion::CaptureResize => 180,
            DeskMotion::NotificationEnter | DeskMotion::SessionEnter => 420,
            DeskMotion::NotificationGroup => 260,
            DeskMotion::NotificationStack | DeskMotion::SessionFade => 320,
            DeskMotion::MediaArt => 220,
            DeskMotion::CalendarPage | DeskMotion::MenuResize => 240,
            DeskMotion::SessionProgress => 280,
            DeskMotion::SearchEntrance => 230,
            DeskMotion::LaunchEffect => 260,
            DeskMotion::SearchOpen => 90,
            DeskMotion::SearchClose => 65,
            DeskMotion::PreviewOpen => 200,
            DeskMotion::PreviewClose => 150,
            DeskMotion::SessionExit => 360,
            DeskMotion::Press | DeskMotion::SwitchWidth => 80,
            DeskMotion::SwitchTravel | DeskMotion::CaptureMarker => 100,
            DeskMotion::Roll | DeskMotion::GridScroll => 140,
            DeskMotion::MarqueeDwell => 500,
            DeskMotion::MarqueeRest => 800,
        }
    }

    /// The curve the motion runs along: out cubic, as the shell animates nearly everything.
    pub const fn curve(self) -> Curve {
        Curve::OutCubic
    }

    /// The duration under `tokens`: 0 when reduced motion is on.
    pub fn duration(self, tokens: &Tokens) -> u64 {
        tokens.motion(self.ms())
    }
}

/// A colour of a desktop surface or mark. See the module docs for how each scheme and the
/// flat palette are derived. `ThemeQml` below is `shell/bingux/Theme.qml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeskPaint {
    /// `ThemeQml.background` (#f5161616): the lock screen and the greeter.
    Background,
    /// `ThemeQml.surface` (#f0303030): a panel.
    Panel,
    /// `ThemeQml.shellSurface` (rgb 27 at 50 %): the top bar, the dock and the sidebar.
    Bar,
    /// `ThemeQml.popupSurface` (rgb 48 at 80 %): a popup card.
    Popup,
    /// `ThemeQml.overlaySurface` (rgb 48 at 55 %): the search and switcher cards.
    Overlay,
    /// `ThemeQml.elevated` (rgba 64 64 69 at 28 %): a card nested in a popup.
    Elevated,
    /// `ThemeQml.hover` (rgba 107 107 112 at 34 %): the hover layer.
    Hover,
    /// `ThemeQml.pressed` (rgba 133 133 138 at 46 %): the press layer.
    Pressed,
    /// `ThemeQml.selection`: the accent at 28 %.
    Selection,
    /// `ThemeQml.switcherSelection` (rgba 184 189 199 at 20 %).
    SwitcherSelection,
    /// `ThemeQml.outline` (rgb 80 at 75 %): the inner edge of a bar, a card and a control.
    Outline,
    /// `ThemeQml.panelOuterOutline` (black at 50 %): the 1 px stroke outside a panel.
    OuterOutline,
    /// `ThemeQml.barDivider` (#20ffffff): a divider on the bar.
    BarDivider,
    /// `ThemeQml.controlOffTrack` (#3c3c40): a switch's off track.
    SwitchOffTrack,
    /// `ThemeQml.controlOffOutline` (#9b9ba0): its edge, 3:1 on the popup.
    SwitchOffOutline,
    /// `ThemeQml.contentShadow` (black at 34 %): the shadow under bar content.
    ContentShadow,
    /// `ThemeQml.text` (#fafafa).
    Text,
    /// `ThemeQml.muted` (#b0b0b0).
    Muted,
    /// `ThemeQml.accent`, the GNOME accent as the shell shows it (lifted towards white under
    /// `prefer-dark`): a search match, the calculator's result, the selected row's label.
    Accent,
    /// `ThemeQml.success` (#8ff0a4).
    Success,
    /// `ThemeQml.warning` (#f9f06b).
    Warning,
    /// `ThemeQml.danger` (#ff7b63).
    Danger,
    /// `ThemeQml.dangerInk` (#ffad90): text on a danger-tinted fill.
    DangerInk,
    /// A slider's boost zone and its marker (`SeekSlider.qml:7`, #ff737d), and the error line of the emoji picker's footer
    /// (`EmojiPicker.qml:741`).
    SliderWarning,
    /// `ThemeQml.tooltipSurface` (rgba 31 31 33 at 82 %).
    TooltipSurface,
    /// `ThemeQml.tooltipOutline` (white at 16 %).
    TooltipOutline,
    /// The text on a tooltip: `ThemeQml.text`.
    TooltipInk,
    /// The secondary text on a tooltip: `ThemeQml.muted`.
    TooltipMuted,
    /// `ThemeQml.recordingIndicator` (#c01c28).
    RecordingIndicator,
    /// `ThemeQml.privacyIndicator` (#ff7800).
    PrivacyIndicator,
    /// `ThemeQml.savingIndicator` (#5a5a60): a recording being written to disk.
    SavingIndicator,
    /// `ThemeQml.notificationBadge` (#e52f3c).
    NotificationBadge,
    /// `ThemeQml.searchRowSeparator`: the text colour at 8 % over the overlay.
    SearchRowSeparator,
    /// `ThemeQml.searchSelectionOutline` (rgba 126 159 200 at 22 %).
    SearchSelectionOutline,
    /// The rule beside a quotation in a note: the muted colour at 55 %.
    NoteQuote,
    /// The viewport of the launcher's file preview on its light background (`SearchPreview.qml:256`, #f4f4f4).
    PreviewLight,
    /// The viewport on its dark background (#222222), and the ink drawn on the light one.
    PreviewDark,
    /// The sheet a page of a document is shown on in that viewport: white, as the paper is.
    PreviewSheet,
    /// `ThemeQml.captureWindowShade` (black at 60 %).
    CaptureWindowShade,
    /// `ThemeQml.captureRegionShade` (black at 53 %).
    CaptureRegionShade,
    /// `ThemeQml.recordingShade` (black at 20 %).
    RecordingShade,
    /// `ThemeQml.captureHighlight`: the accent at 30 %.
    CaptureHighlight,
    /// The white the capture tool draws with: the selection's border, the size label's text and the title of a highlighted window
    /// (`CaptureTool.qml:837-847,972-988`, `color: "white"`).
    CaptureInk,
    /// The ring of a corner marker (`CaptureRegionMarker.qml`, `surfaceColor(rgba(0, 0, 0, 0.4), color)`): black at 40 %, over the
    /// marker's own fill in the flat palette.
    CaptureMarkerRing,
    /// The capture toolbar's close button (`CaptureTool.qml:1144-1152`, #242424 in both looks).
    CaptureClose,
    /// ... under the pointer (#363636).
    CaptureCloseHover,
    /// ... while it is down (#424242).
    CaptureClosePressed,
    /// White, the tint of a folder's highlight and of its inner marks (`Color.white` in `Dock.qml`).
    Highlight,
    /// The ink on the dock's warning badge (`Dock.qml:2316`).
    BadgeInk,
    /// A stand-in for the wallpaper behind glass, for a specimen or a test; the shell has the
    /// real one. A plain mid-tone, so a translucent surface over it reads as it does over
    /// a wallpaper.
    Stage,
}

impl DeskPaint {
    /// The colour in `tokens`: `Theme.qml`'s, with the flat palette and increase contrast
    /// applied. The window's colour scheme does not change it (see the module docs); the accent
    /// colours read `tokens.accent`, which [`Tokens::desktop`] makes the QML's.
    pub fn color(self, tokens: &Tokens) -> Color {
        let flat = tokens.reduce_transparency;
        // `Theme.surfaceColor(foreground, backdrop)`: the flat palette composes over an
        // opaque backdrop, glass keeps its alpha.
        let glass = |foreground: Color, backdrop: Color| {
            if flat {
                over(foreground, backdrop)
            } else {
                foreground
            }
        };
        let grey = |level: f32| rgba(level, level, level, 1.0);
        // The backdrops `Theme.qml` composes the flat palette over.
        let bar = glass(rgba(0.106, 0.106, 0.106, 0.5), grey(0.086));
        let popup = glass(rgba(0.188, 0.188, 0.188, 0.8), grey(0.106));
        let overlay = glass(rgba(0.188, 0.188, 0.188, 0.55), grey(0.106));
        // A state layer over a popup, in the flat palette composed over the popup itself.
        let layer = |tint: Color| glass(tint, popup);
        let accent = tokens.accent;
        match self {
            DeskPaint::Background => glass(rgba(0.086, 0.086, 0.086, 0.96), grey(0.086)),
            DeskPaint::Panel => glass(rgba(0.188, 0.188, 0.188, 0.94), grey(0.188)),
            DeskPaint::Bar => bar,
            DeskPaint::Popup => popup,
            DeskPaint::Overlay => overlay,
            DeskPaint::Elevated => glass(rgba(0.25, 0.25, 0.27, 0.28), grey(0.188)),
            DeskPaint::Hover => layer(rgba(0.42, 0.42, 0.44, 0.34)),
            DeskPaint::Pressed => layer(rgba(0.52, 0.52, 0.54, 0.46)),
            DeskPaint::Selection => glass(accent.with_af32(0.28), popup),
            DeskPaint::SwitcherSelection => layer(rgba(0.72, 0.74, 0.78, 0.20)),
            DeskPaint::Outline if tokens.high_contrast => tokens.outline,
            DeskPaint::Outline => layer(rgba(0.314, 0.314, 0.314, 0.75)),
            DeskPaint::OuterOutline if flat => grey(0.043),
            DeskPaint::OuterOutline => rgba(0.0, 0.0, 0.0, 0.5),
            DeskPaint::BarDivider => glass(rgba(1.0, 1.0, 1.0, 0.125), bar),
            DeskPaint::SwitchOffTrack => Color::from_rgb(0x3c, 0x3c, 0x40),
            DeskPaint::SwitchOffOutline => Color::from_rgb(0x9b, 0x9b, 0xa0),
            DeskPaint::ContentShadow if flat => Color::TRANSPARENT,
            DeskPaint::ContentShadow => rgba(0.0, 0.0, 0.0, 0.34),
            DeskPaint::Text if !tokens.high_contrast => Color::from_rgb(0xfa, 0xfa, 0xfa),
            DeskPaint::Text => tokens.text,
            DeskPaint::Muted if !tokens.high_contrast => Color::from_rgb(0xb0, 0xb0, 0xb0),
            DeskPaint::Muted => tokens.muted,
            DeskPaint::Accent => accent,
            DeskPaint::Success => Color::from_rgb(0x8f, 0xf0, 0xa4),
            DeskPaint::Warning => Color::from_rgb(0xf9, 0xf0, 0x6b),
            DeskPaint::Danger => Color::from_rgb(0xff, 0x7b, 0x63),
            DeskPaint::DangerInk => Color::from_rgb(0xff, 0xad, 0x90),
            DeskPaint::SliderWarning => Color::from_rgb(0xff, 0x73, 0x7d),
            DeskPaint::TooltipSurface => glass(rgba(0.12, 0.12, 0.13, 0.82), grey(0.106)),
            DeskPaint::TooltipOutline => glass(rgba(1.0, 1.0, 1.0, 0.16), popup),
            DeskPaint::TooltipInk => Color::from_rgb(0xfa, 0xfa, 0xfa),
            DeskPaint::TooltipMuted => Color::from_rgb(0xb0, 0xb0, 0xb0),
            DeskPaint::RecordingIndicator => Color::from_rgb(0xc0, 0x1c, 0x28),
            DeskPaint::PrivacyIndicator => Color::from_rgb(0xff, 0x78, 0x00),
            DeskPaint::SavingIndicator => Color::from_rgb(0x5a, 0x5a, 0x60),
            DeskPaint::NotificationBadge => Color::from_rgb(0xe5, 0x2f, 0x3c),
            DeskPaint::SearchRowSeparator => {
                glass(DeskPaint::Text.color(tokens).with_af32(0.08), overlay)
            }
            DeskPaint::NoteQuote => DeskPaint::Muted.color(tokens).with_a(140),
            DeskPaint::SearchSelectionOutline => glass(Color::from_argb(56, 126, 159, 200), popup),
            DeskPaint::CaptureWindowShade => glass(Color::from_argb(153, 0, 0, 0), grey(0.20)),
            DeskPaint::CaptureRegionShade => glass(Color::from_argb(136, 0, 0, 0), grey(0.20)),
            DeskPaint::RecordingShade => glass(Color::from_argb(51, 0, 0, 0), grey(0.20)),
            DeskPaint::CaptureHighlight => glass(accent.with_af32(0.30), popup),
            DeskPaint::CaptureInk => Color::WHITE,
            DeskPaint::CaptureMarkerRing => glass(
                Color::from_argb(102, 0, 0, 0),
                DeskPaint::Text.color(tokens),
            ),
            DeskPaint::CaptureClose => Color::from_rgb(0x24, 0x24, 0x24),
            DeskPaint::CaptureCloseHover => Color::from_rgb(0x36, 0x36, 0x36),
            DeskPaint::CaptureClosePressed => Color::from_rgb(0x42, 0x42, 0x42),
            DeskPaint::Highlight => Color::WHITE,
            DeskPaint::BadgeInk => Color::from_rgb(0x16, 0x16, 0x16),
            DeskPaint::PreviewLight => Color::from_rgb(0xf4, 0xf4, 0xf4),
            DeskPaint::PreviewDark => Color::from_rgb(0x22, 0x22, 0x22),
            DeskPaint::PreviewSheet => Color::WHITE,
            DeskPaint::Stage => Color::from_rgb(0x2a, 0x36, 0x46),
        }
    }
}

impl Tokens {
    /// These tokens for software rendering, as `Theme.qml` is when `softwareRendering` is on:
    /// the flat palette (opaque surfaces, no shadow or blur) and no motion
    /// (`reducedMotion: env || softwareRendering`).
    pub fn flat_desktop(self) -> Self {
        Self {
            reduce_transparency: true,
            reduced_motion: true,
            ..self
        }
    }
}

/// `Theme.usageColor(percent)`: the colour of a reading as it nears its limit: `normal` up to
/// 80 %, warning from 80, danger from 95. A value that is not a finite number is `normal`.
pub fn usage_paint(percent: f64, normal: DeskPaint) -> DeskPaint {
    if !percent.is_finite() {
        normal
    } else if percent >= Desk::USAGE_DANGER {
        DeskPaint::Danger
    } else if percent >= Desk::USAGE_WARNING {
        DeskPaint::Warning
    } else {
        normal
    }
}

/// What an account asks of the login screen (`AuthTheme.apply`): its colour scheme, its accent and whether it wants no motion.
///
/// The lock screen is always the default, dark look. The login screen is the look of the account it shows: a light scheme
/// tints softly and, over no picture, switches to dark ink; an accent tints the gradient behind the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionLook {
    /// The account's colour scheme is light (`AuthTheme.light`).
    pub light: bool,
    /// The account's accent colour; `None` is the shell's own (`Theme.accent`).
    pub accent: Option<Color>,
    /// The account asks for reduced motion. The host adds its own request and the policy's by setting this too.
    pub reduce_motion: bool,
    /// A picture is on screen. Over a picture the ink stays white whatever the scheme (`AuthTheme.wallpaperShown`).
    pub wallpaper_shown: bool,
}

impl Default for SessionLook {
    fn default() -> Self {
        Self {
            light: false,
            accent: None,
            reduce_motion: false,
            wallpaper_shown: false,
        }
    }
}

impl SessionLook {
    /// The light scheme with no picture behind it: the screen is pale, so its ink is dark (`AuthTheme.darkInk`).
    pub fn dark_ink(&self) -> bool {
        self.light && !self.wallpaper_shown
    }
}

/// `Qt.tint(base, over)`: `over` composited over `base` at its own alpha.
fn qt_tint(base: Color, over: Color) -> Color {
    let at = f32::from(over.a()) / 255.0;
    let mix = |b: u8, o: u8| (f32::from(b) * (1.0 - at) + f32::from(o) * at).round() as u8;
    Color::from_rgb(
        mix(base.r(), over.r()),
        mix(base.g(), over.g()),
        mix(base.b(), over.b()),
    )
}

/// The colours of the lock screen's own surfaces (`AuthTheme.qml:34-41`, and the fixed whites of `SessionLink.qml` and
/// `AuthCard.qml`): white ink over the user's wallpaper, because its colours are arbitrary. The lock is always the default
/// [`SessionLook`]; the login screen takes the account's ([`SessionPalette::look`]), whose dark ink is the one other palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionPalette {
    /// The look is the light scheme over no picture: the ink is dark.
    pub dark_ink: bool,
    /// The track of a progress bar: `AuthProgress.qml:55`.
    pub track: Color,
    /// The clock, the name, the field's text and its icon: `AuthTheme.ink`.
    pub ink: Color,
    /// The hint, the placeholder: `AuthTheme.inkMuted`.
    pub ink_muted: Color,
    /// An error status: `Theme.danger`.
    pub danger: Color,
    /// The field's tint: `AuthTheme.glass`.
    pub glass: Color,
    /// The field's outline: `AuthTheme.glassOutline`.
    pub glass_outline: Color,
    /// The field's outline while it has the keyboard: `AuthTheme.glassOutlineFocus`.
    pub glass_outline_focus: Color,
    /// The submit arrow's disc at rest and pressed (`AuthCard.qml:283`).
    pub arrow: Color,
    /// ... pressed.
    pub arrow_pressed: Color,
    /// A link's fill at rest (`SessionLink.qml:357`): nothing, as transparent as white can be.
    pub link_rest: Color,
    /// A link's fill under the pointer or the keyboard focus (`SessionLink.qml:357`).
    pub link_hover: Color,
    /// ... pressed.
    pub link_pressed: Color,
    /// A link's focus ring.
    pub link_ring: Color,
    /// The 1 px ring over an avatar (`UserAvatar.qml:334`).
    pub avatar_ring: Color,
    /// The shadow under the avatar (`UserAvatar.qml:322-330`): black at 0.35.
    pub avatar_shadow: Color,
    /// The shadow under the clock's text (`AuthClock.qml:326-334`): black at 0.4.
    pub clock_shadow: Color,
    /// The shadow under the account's name (`AuthCard.qml:104-111`): black at 0.45.
    pub name_shadow: Color,
    /// The error words under the rows of the layout menu (`InputSourceSelector.qml`, `#f4a340`).
    pub layout_warning: Color,
}

impl SessionPalette {
    /// The lock screen's palette.
    pub fn lock(tokens: &Tokens) -> Self {
        Self::look(tokens, &SessionLook::default())
    }

    /// The palette of an account's login screen (`AuthTheme.qml:34-39`).
    pub fn look(tokens: &Tokens, look: &SessionLook) -> Self {
        let dark_ink = look.dark_ink();
        let white = |alpha: f32| rgba(1.0, 1.0, 1.0, alpha);
        Self {
            dark_ink,
            track: if dark_ink {
                rgba(0.0, 0.0, 0.0, 0.14)
            } else {
                white(0.22)
            },
            ink: if dark_ink {
                Color::from_rgb(0x1d, 0x1d, 0x20)
            } else {
                white(1.0)
            },
            ink_muted: if dark_ink {
                rgba(0.114, 0.114, 0.125, 0.72)
            } else {
                white(0.72)
            },
            danger: if dark_ink {
                Color::from_rgb(0xc0, 0x1c, 0x28)
            } else {
                DeskPaint::Danger.color(tokens)
            },
            glass: if dark_ink { white(0.55) } else { white(0.16) },
            glass_outline: if dark_ink {
                rgba(0.0, 0.0, 0.0, 0.16)
            } else {
                white(0.22)
            },
            glass_outline_focus: if dark_ink {
                rgba(0.0, 0.0, 0.0, 0.5)
            } else {
                white(0.6)
            },
            arrow: white(0.3),
            arrow_pressed: white(0.45),
            link_rest: white(0.0),
            link_hover: white(0.18),
            link_pressed: white(0.3),
            link_ring: white(0.5),
            avatar_ring: white(0.18),
            avatar_shadow: Color::BLACK.with_af32(0.35),
            clock_shadow: Color::BLACK.with_af32(0.4),
            name_shadow: Color::BLACK.with_af32(0.45),
            layout_warning: Color::from_rgb(0xf4, 0xa3, 0x40),
        }
    }

    /// The stops of the scrim over a wallpaper (`BackgroundView.qml:226-249`): black at 0.22 at the top, 0.04 in the middle and
    /// 0.42 at the bottom, so the clock and the field stay readable over any picture.
    pub fn scrim() -> [Color; 3] {
        [
            Color::BLACK.with_af32(0.22),
            Color::BLACK.with_af32(0.04),
            Color::BLACK.with_af32(0.42),
        ]
    }

    /// The top and bottom of the gradient behind the screen when there is no wallpaper: the accent darkened by 1.7 and by
    /// 3.6 (`AuthTheme.qml:40-41`).
    pub fn tint(tokens: &Tokens) -> (Color, Color) {
        (qt_darker(tokens.accent, 1.7), qt_darker(tokens.accent, 3.6))
    }

    /// [`tint`](Self::tint) for an account's look: its accent, and in the light scheme a pale base with the accent over it at
    /// 0.3 at the top and 0.45 at the bottom (`AuthTheme.qml:40-41`).
    pub fn tint_for(tokens: &Tokens, look: &SessionLook) -> (Color, Color) {
        let accent = look.accent.unwrap_or(tokens.accent);
        if look.light {
            let over = |alpha: f32| {
                Color::from_argb(
                    (alpha * 255.0).round() as u8,
                    accent.r(),
                    accent.g(),
                    accent.b(),
                )
            };
            (
                qt_tint(Color::from_rgb(0xf4, 0xf5, 0xf8), over(0.3)),
                qt_tint(Color::from_rgb(0xdf, 0xe2, 0xea), over(0.45)),
            )
        } else {
            (qt_darker(accent, 1.7), qt_darker(accent, 3.6))
        }
    }
}

/// The lock clock's time (`AuthClock.qml:350-353`): 120 px Light, letters 3 px closer. Its line is the font's natural one;
/// Qt's `lineHeight: 0.85` shortens the box ([`CLOCK_LINE_SCALE`]) and leaves the glyphs where the full line puts them,
/// so the label keeps the natural line and the box around it is the short one.
pub const CLOCK_TIME: TextStyle = TextStyle {
    size: TextSize::Clock,
    weight: FontWeight::LIGHT,
    ink: Ink::Desk(DeskPaint::Text),
    leading: Leading::NATURAL,
    tracking: -3.0,
    tabular: false,
    mono: false,
};

/// How much of its natural line the lock clock's time box keeps (`AuthClock.qml:354`, `lineHeight: 0.85`).
pub(crate) const CLOCK_LINE_SCALE: f32 = 0.85;

/// `rect` lifted off the lock screen by the avatar's shadow (`UserAvatar.qml:322-330`): 6 px down, an 18 px blur.
pub(crate) fn avatar_lifted(rect: Rect, palette: &SessionPalette) -> Rect {
    rect.shadow(
        Shadow::new()
            .position(ShadowPosition::Normal)
            .y(6.0)
            .blur(18.0)
            .color(palette.avatar_shadow),
    )
}

/// The colour `at` (0 to 1) of the way from `from` to `to`, channel by channel with the alpha.
pub(crate) fn mix_colour(from: Color, to: Color, at: f32) -> Color {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * at).round() as u8;
    Color::from_argb(
        mix(from.a(), to.a()),
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
    )
}

/// `Qt.hsla(h, s, l, 1)`.
fn hsl(hue: f32, saturation: f32, lightness: f32) -> Color {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue * 6.0;
    let x = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = lightness - chroma / 2.0;
    let byte = |value: f32| ((value + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::from_rgb(byte(r), byte(g), byte(b))
}

/// The monogram's hue, 0 to 1: `(hash * 31 + code) mod 360` over the name's UTF-16 units, divided by 360
/// (`UserAvatar.qml:282-287`).
pub fn monogram_hue(name: &str) -> f32 {
    let hash = name
        .encode_utf16()
        .fold(0_u32, |hash, unit| (hash * 31 + u32::from(unit)) % 360);
    hash as f32 / 360.0
}

/// The monogram's gradient, top and bottom (`UserAvatar.qml:288-289`).
pub fn monogram_colours(name: &str) -> (Color, Color) {
    if name.trim().is_empty() {
        return (
            Color::from_rgb(0xb8, 0xbe, 0xc6),
            Color::from_rgb(0x8d, 0x94, 0x9c),
        );
    }
    let hue = monogram_hue(name);
    (hsl(hue, 0.42, 0.72), hsl(hue, 0.48, 0.52))
}

/// `Theme.insetRadius(outer, padding)`: the radius of a box `padding` px inside a box of
/// radius `outer`, never negative. [`super::Radius::nested`] picks a token; this is the number.
pub fn inset_radius(outer: f32, padding: f32) -> f32 {
    (outer - padding).max(0.0)
}

/// The desktop's body text: 14 px, regular, in the text colour (`Theme.fontSize`). A QML `Text`
/// is one line of its font's natural height, about 1.21 times the size for the shell's face;
/// the leading of the desktop styles is that multiple.
pub const DESK_TEXT: TextStyle = TextStyle {
    size: TextSize::Md,
    weight: FontWeight::NORMAL,
    ink: Ink::Desk(DeskPaint::Text),
    leading: Leading::NATURAL,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// [`DESK_TEXT`] at the semibold weight (`Font.DemiBold`, 600): a tooltip row's label, a count.
pub const DESK_TEXT_STRONG: TextStyle = TextStyle {
    weight: FontWeight::SEMI_BOLD,
    ..DESK_TEXT
};

/// The desktop's small text: 12 px in the muted colour (`Theme.fontSmall`), for a subtitle,
/// a hint, a value.
pub const DESK_CAPTION: TextStyle = TextStyle {
    size: TextSize::Dense,
    ink: Ink::Desk(DeskPaint::Muted),
    ..DESK_TEXT
};

/// [`DESK_TEXT`] at `Theme.fontSmall` (12 px) in the text colour: a reading's value, a section's name.
pub const DESK_SMALL: TextStyle = TextStyle {
    size: TextSize::Dense,
    ..DESK_TEXT
};

/// [`DESK_SMALL`] semibold (`Font.DemiBold`): the title of a section of a popup page.
pub const DESK_SMALL_STRONG: TextStyle = TextStyle {
    weight: FontWeight::SEMI_BOLD,
    ..DESK_SMALL
};

/// The 10 px muted text under and over a graph and over a core's graph, with tabular digits.
pub const DESK_MICRO: TextStyle = TextStyle {
    size: TextSize::Micro,
    tabular: true,
    ..DESK_CAPTION
};

/// [`DESK_TEXT`] at the medium weight (`Font.Medium`, 500): the title of a graph, the active window of the dock's menu
/// (`DockAppMenu.qml:320`).
pub const DESK_TEXT_MEDIUM: TextStyle = TextStyle {
    weight: FontWeight::MEDIUM,
    ..DESK_TEXT
};

/// [`DESK_CAPTION`] at the semibold weight (`Font.DemiBold`): a section header of a menu
/// (`DockAppMenu.qml:459`).
pub const DESK_CAPTION_STRONG: TextStyle = TextStyle {
    weight: FontWeight::SEMI_BOLD,
    ..DESK_CAPTION
};

/// [`DESK_CAPTION`] at the medium weight (`Font.Medium`, 500): a notification group's counter and its toggle's label.
pub const DESK_CAPTION_MEDIUM: TextStyle = TextStyle {
    weight: FontWeight::MEDIUM,
    ..DESK_CAPTION
};

/// A rolling number of a graph (`RollingNumber.qml`: medium, tabular digits) at the size `size`: 26 px
/// ([`TextSize::Metric`]) for a usage, 24 ([`TextSize::Stat`]) for the processor, 18 ([`TextSize::Heading`]) for a rate.
pub const fn desk_readout(size: TextSize) -> TextStyle {
    TextStyle {
        size,
        weight: FontWeight::MEDIUM,
        tabular: true,
        ..DESK_TEXT
    }
}

/// A card's heading: 16 px, semibold (`Theme.fontHeading`).
pub const DESK_HEADING: TextStyle = TextStyle {
    size: TextSize::Lg,
    weight: FontWeight::SEMI_BOLD,
    ..DESK_TEXT
};

/// `Qt.darker(colour, factor)`: the colour's value in HSV divided by `factor`.
pub(crate) fn qt_darker(colour: Color, factor: f32) -> Color {
    let (hue, saturation, value) = hsv(colour);
    from_hsv(hue, saturation, value / factor, colour.a())
}

/// `Qt.lighter(colour, factor)`: the value multiplied by `factor`; what passes full value is
/// taken from the saturation, as Qt does.
pub(crate) fn qt_lighter(colour: Color, factor: f32) -> Color {
    let (hue, saturation, value) = hsv(colour);
    let value = value * factor;
    if value > 1.0 {
        from_hsv(hue, (saturation - (value - 1.0)).max(0.0), 1.0, colour.a())
    } else {
        from_hsv(hue, saturation, value, colour.a())
    }
}

fn hsv(colour: Color) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(colour.r()) / 255.0,
        f32::from(colour.g()) / 255.0,
        f32::from(colour.b()) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    let saturation = if max == 0.0 { 0.0 } else { delta / max };
    (hue, saturation, max)
}

fn from_hsv(hue: f32, saturation: f32, value: f32, alpha: u8) -> Color {
    let chroma = value * saturation;
    let x = chroma * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hue as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let shift = value - chroma;
    let to8 = |channel: f32| ((channel + shift) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::from_argb(alpha, to8(r), to8(g), to8(b))
}

/// `rect` framed as a desktop card drawn in the tree (`ShellPopup.qml`'s `material`,
/// `PanelOutline.qml` and `PopupShadow.qml`): rounded by `radius`, the 1 px
/// [`DeskPaint::Outline`] inside, the 1 px [`DeskPaint::OuterOutline`] stroke outside, and the
/// three shadow layers of [`POPUP_SHADOW`] unless the surface is flat. The frame paints no fill:
/// the fill goes in a box 1 px inside it, so the inner outline blends over what is behind the
/// card and not over the fill, as the QML's does (a reference frame reads 65 where a line over
/// the fill reads 70).
pub(crate) fn card_frame(rect: Rect, tokens: &Tokens, radius: f32) -> Rect {
    let mut rect = outlined_frame(
        rect,
        radius,
        DeskPaint::Outline.color(tokens),
        Some(DeskPaint::OuterOutline.color(tokens)),
    );
    if !tokens.reduce_transparency {
        for layer in POPUP_SHADOW {
            rect = rect.shadow(
                Shadow::new()
                    .position(ShadowPosition::Normal)
                    .x(layer.x)
                    .y(layer.y)
                    .blur(layer.blur)
                    .spread(layer.spread)
                    .color(Color::BLACK.with_af32(layer.opacity)),
            );
        }
    }
    rect
}

/// `rect` framed as a notification card drawn in the tree (`NotificationStack.qml`'s card): rounded by
/// [`Desk::NOTIFICATION_RADIUS`], the two outlines of [`card_frame`] and the shadow of [`NOTIFICATION_SHADOW`] unless the
/// surface is flat. Paints no fill, as [`card_frame`] does not.
pub(crate) fn notification_frame(rect: Rect, tokens: &Tokens) -> Rect {
    let rect = outlined_frame(
        rect,
        Desk::NOTIFICATION_RADIUS,
        DeskPaint::Outline.color(tokens),
        Some(DeskPaint::OuterOutline.color(tokens)),
    );
    if tokens.reduce_transparency {
        return rect;
    }
    rect.shadow(
        Shadow::new()
            .position(ShadowPosition::Normal)
            .x(NOTIFICATION_SHADOW.x)
            .y(NOTIFICATION_SHADOW.y)
            .blur(NOTIFICATION_SHADOW.blur)
            .spread(NOTIFICATION_SHADOW.spread)
            .color(Color::BLACK.with_af32(NOTIFICATION_SHADOW.opacity)),
    )
}

/// `rect` rounded by `radius` with a 1 px line of `inner` just inside its edge and, when `outer` is
/// given, a 1 px stroke of it just outside: a card with no shadow (`OsdCard.qml` and its
/// `PanelOutline`). Paints no fill, as [`card_frame`] does not.
pub(crate) fn outlined_frame(rect: Rect, radius: f32, inner: Color, outer: Option<Color>) -> Rect {
    let stroke = |alignment: BorderAlignment, colour: Color| {
        Border::new()
            .width(BorderWidth {
                top: 1.0,
                right: 1.0,
                bottom: 1.0,
                left: 1.0,
            })
            .alignment(alignment)
            .fill(colour)
    };
    let rect = rect
        .corner_radius(radius)
        .border(stroke(BorderAlignment::Inner, inner));
    match outer {
        Some(outer) => rect.border(stroke(BorderAlignment::Outer, outer)),
        None => rect,
    }
}

/// White at `alpha`: the ink and the glass of the login screen's frosted surfaces, which sit on an arbitrary wallpaper.
pub(crate) fn white(alpha: f32) -> Color {
    rgba(1.0, 1.0, 1.0, alpha)
}

/// Black at `alpha`: a shadow or a dimming layer over the login screen.
pub(crate) fn black(alpha: f32) -> Color {
    rgba(0.0, 0.0, 0.0, alpha)
}

/// Nothing: the fill of a box that is there for its outline, its clip or its place.
pub(crate) const CLEAR: Color = Color::TRANSPARENT;

/// The weights of the login screen's labels (`Font.Normal`, `Font.Medium`, `Font.DemiBold`).
pub(crate) const WEIGHT_NORMAL: FontWeight = FontWeight::NORMAL;
pub(crate) const WEIGHT_MEDIUM: FontWeight = FontWeight::MEDIUM;
pub(crate) const WEIGHT_SEMI_BOLD: FontWeight = FontWeight::SEMI_BOLD;

/// The tint of the account list's frosted sheet (`AccountPicker.qml:86-96`): translucent white over a pale screen, a dark
/// translucent fill otherwise, and the same fill nearly opaque when the look has no translucency.
pub(crate) fn sheet_tint(dark_ink: bool, flat: bool) -> Color {
    if dark_ink {
        white(0.7)
    } else if flat {
        Color::from_argb(245, 31, 31, 36)
    } else {
        Color::from_argb(107, 26, 26, 31)
    }
}

/// The tint of the power panel's frosted surface (`BsmPowerMenu.qml:60-68`): a dark translucent fill, nearly opaque when the
/// look has no translucency.
pub(crate) fn panel_tint(flat: bool) -> Color {
    if flat {
        Color::from_argb(245, 31, 31, 36)
    } else {
        Color::from_argb(115, 26, 26, 31)
    }
}

/// `rect` rounded by `radius` px and filled with `colour`: a box of the login screen whose corner is half of a measured side,
/// which no [`Radius`](super::Radius) names.
pub(crate) fn filled_round(rect: Rect, radius: f32, colour: Color) -> Rect {
    rect.corner_radius(radius).background(colour)
}

/// `rect` rounded by `radius` px that clips what it holds to its corners.
pub(crate) fn clipped_round(rect: Rect, radius: f32) -> Rect {
    rect.corner_radius(radius).overflow(Overflow::Clip)
}

/// `rect` clipped to its own edge.
pub(crate) fn clipped(rect: Rect) -> Rect {
    rect.overflow(Overflow::Clip)
}

/// `rect` with a ring of `width` px just inside its edge, rounded by `radius`: a focus ring that keeps to the box
/// (`SessionRow.qml`'s `border.width: 2` while the row has the keyboard).
pub(crate) fn inner_ring(rect: Rect, radius: f32, width: f32, colour: Color) -> Rect {
    rect.corner_radius(radius).border(
        Border::new()
            .width(BorderWidth {
                top: width,
                right: width,
                bottom: width,
                left: width,
            })
            .alignment(BorderAlignment::Inner)
            .fill(colour),
    )
}

/// A line of text in `style` at `px` logical pixels, in `colour`: a size a surface measures at run time from its own scale (the
/// installer card's type is `round(17 * uiScale)`), which no [`TextSize`] names.
pub(crate) fn px_label(
    style: crate::typography::TextStyle,
    tokens: &Tokens,
    text: impl Into<String>,
    px: f32,
    colour: Color,
) -> Label {
    style.label_filled(tokens, text, colour).font_size(px)
}

/// [`px_label`] that wraps, with lines `leading` apart: [`Leading::NATURAL`](crate::typography::Leading::NATURAL) for a QML
/// `Text` that sets no `lineHeight`, `Leading::Natural(m)` for `lineHeight: m` (module [`crate::line_height`] has Qt's rule).
pub(crate) fn px_paragraph(
    style: crate::typography::TextStyle,
    tokens: &Tokens,
    text: impl Into<String>,
    px: f32,
    leading: crate::typography::Leading,
    colour: Color,
) -> Paragraph {
    style
        .paragraph_filled(tokens, text, colour)
        .font_size(px)
        .line_height(leading.multiple(px, style.mono))
}

/// [`px_paragraph`] for a QML `Text` with a `lineHeight` of `multiple` above 1, drawn where Qt draws it: Qt keeps the
/// extra of each line under the glyphs, the paragraph engine puts part of it over them, so the paragraph sits higher by
/// [`skia_lift`](crate::line_height::skia_lift) and has the same box (the pitch times the lines). Its width is the
/// room it is given.
pub(crate) fn px_qml_paragraph(
    style: crate::typography::TextStyle,
    tokens: &Tokens,
    text: impl Into<String>,
    px: f32,
    multiple: f32,
    colour: Color,
) -> Rect {
    let lift = crate::line_height::skia_lift(px, multiple, style.mono);
    rect()
        .width(Size::fill())
        .offset_y(-lift)
        .child(px_paragraph(
            style,
            tokens,
            text,
            px,
            crate::typography::Leading::Natural(multiple),
            colour,
        ))
}

/// `rect` whose text, inherited by what it holds (a text input), is `px` logical pixels.
pub(crate) fn px_inherit(rect: Rect, px: f32) -> Rect {
    rect.font_size(px)
}

/// The colours of an OSD card (`OsdCard.qml`'s `color`, `ink`, `inkMuted`, `accent`, `tileColor`
/// and `trackColor`, and the outline). The desktop's are the shell's tokens; the lock screen's
/// (`SessionOsd.qml:85-92`) are a translucent black with white ink, because its wallpaper is
/// arbitrary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OsdPalette {
    /// The fill of the card, and of the notch at the normal level of an amplified bar.
    pub surface: Color,
    /// The 1 px line inside the card's edge.
    pub outline: Color,
    /// The 1 px stroke outside it (`PanelOutline`), none on the lock screen.
    pub outer_outline: Option<Color>,
    /// The title and the percentage.
    pub ink: Color,
    /// The detail line and a muted or unavailable icon.
    pub muted: Color,
    /// A live icon and the filled part of the bar.
    pub accent: Color,
    /// The tile behind the icon.
    pub tile: Color,
    /// The bar's track.
    pub track: Color,
}

impl OsdPalette {
    /// The desktop's: `Theme.popupSurface`, `outline`, `panelOuterOutline`, `text`, `muted`,
    /// `accent`, `elevated`, and `outline` again for the track.
    pub fn desktop(tokens: &Tokens) -> Self {
        Self {
            surface: DeskPaint::Popup.color(tokens),
            outline: DeskPaint::Outline.color(tokens),
            outer_outline: Some(DeskPaint::OuterOutline.color(tokens)),
            ink: DeskPaint::Text.color(tokens),
            muted: DeskPaint::Muted.color(tokens),
            accent: tokens.accent,
            tile: DeskPaint::Elevated.color(tokens),
            track: DeskPaint::Outline.color(tokens),
        }
    }

    /// The lock screen's (`SessionOsd.qml:85-92`).
    pub fn session() -> Self {
        Self {
            surface: rgba(0.0, 0.0, 0.0, 0.42),
            outline: rgba(1.0, 1.0, 1.0, 0.16),
            outer_outline: None,
            ink: rgba(1.0, 1.0, 1.0, 1.0),
            muted: rgba(1.0, 1.0, 1.0, 0.72),
            accent: rgba(1.0, 1.0, 1.0, 1.0),
            tile: rgba(1.0, 1.0, 1.0, 0.12),
            track: rgba(1.0, 1.0, 1.0, 0.22),
        }
    }
}

#[cfg(test)]
mod session_colour_tests {
    use super::*;

    fn channels(colour: Color) -> (u8, u8, u8) {
        (colour.r(), colour.g(), colour.b())
    }

    #[test]
    fn an_unnamed_account_is_grey() {
        let (top, bottom) = monogram_colours("  ");
        assert_eq!(channels(top), (0xb8, 0xbe, 0xc6));
        assert_eq!(channels(bottom), (0x8d, 0x94, 0x9c));
    }

    #[test]
    fn the_hue_follows_the_name_as_the_qml_hashes_it() {
        // `(hash * 31 + code) mod 360` over "node": n=110, o=111, d=100, e=101.
        let expected = ((((110 * 31 + 111) % 360) * 31 + 100) % 360 * 31 + 101) % 360;
        assert_eq!(monogram_hue("node"), expected as f32 / 360.0);
        assert!(
            (monogram_hue("node") - 2.0 / 360.0).abs() < 1e-6,
            "the reference account is the hue of 2 degrees"
        );
    }

    #[test]
    fn hsl_matches_the_primary_cases() {
        assert_eq!(channels(hsl(0.0, 1.0, 0.5)), (255, 0, 0));
        assert_eq!(channels(hsl(1.0 / 3.0, 1.0, 0.5)), (0, 255, 0));
        assert_eq!(channels(hsl(0.0, 0.0, 0.5)), (128, 128, 128));
    }

    #[test]
    fn a_mix_is_the_colour_part_of_the_way() {
        let from = Color::from_argb(0, 0, 0, 0);
        let to = Color::from_argb(200, 100, 50, 10);
        assert_eq!(mix_colour(from, to, 0.0), from);
        assert_eq!(mix_colour(from, to, 1.0), to);
        assert_eq!(
            (mix_colour(from, to, 0.5).a(), mix_colour(from, to, 0.5).r()),
            (100, 50)
        );
    }
}
