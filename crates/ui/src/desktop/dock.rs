//! The dock's tiles: `Dock.qml`'s button, `AppIcon.qml`, `DockBadge.qml`, `DockWindowIndicators.qml` and `DockFolderIcon.qml`.
//!
//! A [`DockStrip`] is the row of tiles inside the dock surface, drawn from numbers a host works out and animates: where each
//! tile's slot is, how far it is moved, its opacity and scale, the fill under it, the badges of its icon, the dots under it.
//! Nothing here keeps time. The host samples every motion of the QML (a tile coming in, making room for a dragged one, a dot
//! growing) at the time of a frame and hands the strip the result, so the frame is a function of its props.
//!
//! The surface itself (its fill, its two outlines and the blur behind it) is the host's, as a popup card's is: [`DockChrome`]
//! says what to draw.

use freya::prelude::*;

use crate::app_icon::app_icon;
use crate::component::ComponentName;

use super::accent::icon_accent;
use super::count::animated_count;
use super::symbolic::symbolic_icon;
use crate::style::desktop::{DESK_CAPTION, DESK_TEXT_STRONG, Desk};
use crate::style::*;
use crate::surface::{mix, over, use_tokens};
use crate::theme::{Tokens, accent_for};
use crate::typography::Ink;

/// The divider between the pinned and the other tiles is a line this wide (`Dock.qml`).
const DIVIDER: f32 = 1.0;

/// The fill under a tile (`Dock.qml:2245-2253`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Plate {
    #[default]
    Clear,
    /// The app has the focused window: the elevated card.
    Active,
    /// The pointer is on the tile, or its menu is open.
    Hover,
    /// A button is down on it.
    Pressed,
}

/// The badges of an app's icon, each with how visible it is, 0 to 1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Badges {
    /// The notification count and its opacity.
    pub notifications: (u32, f32),
    /// The app is playing sound.
    pub audio: f32,
    /// A launch failed: the warning mark.
    pub failure: f32,
    /// A tile dragged over the pinned section would be pinned.
    pub pin: f32,
    /// The app is a Steam game (`AppIcon.qml:143-152`): the Steam mark, top left.
    pub steam: f32,
}

/// An app's tile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppBody {
    /// The icon name, or a path.
    pub icon: String,
    pub show_icon: bool,
    /// The name shown under the icon when the app is shown as text.
    pub label: Option<String>,
    /// The launch failed: the icon is half as strong, and grey where the renderer can desaturate.
    pub faded: bool,
    pub badges: Badges,
    /// Whether the icon has its drop shadow, the clear ring round each badge and the grey of a failed launch
    /// (`layer.enabled: !Theme.softwareRendering`): the renderers that draw the glass palette, not the flat one.
    pub effects: bool,
}

/// One small icon of a closed folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Mini {
    pub icon: String,
    /// The app has the focus: it has a plate.
    pub active: bool,
}

/// A folder's tile (`DockFolderIcon.qml`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderBody {
    /// The accent name of its colour.
    pub color: String,
    /// The tile's side: the icon size.
    pub size: f32,
    /// A drag is over it: its opacity, pulsing between 1 and 0.68.
    pub pulse: Option<f32>,
    /// Its card is open: the tile is a little stronger and its icons are in the card.
    pub open: bool,
    pub minis: Vec<Mini>,
    /// How many apps the grid does not hold: its last cell says "+N".
    pub more: usize,
    pub columns: usize,
    /// The app that has the focus when the grid does not show it: its icon, in a badge at the tile's corner.
    pub outside_active: Option<String>,
}

/// What a tile shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    App(AppBody),
    Folder(FolderBody),
}

/// A dot of the strip under a tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    /// The room's left edge and width.
    pub x: f32,
    pub slot: f32,
    /// The dot's width; it is 6 high.
    pub width: f32,
    /// 0 is the muted colour and 1 the accent.
    pub mix: f32,
    pub opacity: f32,
    pub scale: f32,
}

/// The pill that stands for the dots while a launch waits (`DockWindowIndicators.qml:63-94`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadingPill {
    pub opacity: f32,
    /// The alpha of the pill's accent track.
    pub track: f32,
    /// The bar inside it: left, width, top and height.
    pub bar: (f32, f32, f32, f32),
}

/// The window dots under a tile, as drawn (`DockWindowIndicators.qml`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Indicators {
    /// The strip's width; it is not drawn when 0.
    pub width: f32,
    pub pill: Option<LoadingPill>,
    /// How visible the dots are while the pill hands over to them.
    pub dots_opacity: f32,
    pub dots: Vec<Dot>,
    /// Where the viewport the dots are clipped to starts and how wide it is, and how far the dots are scrolled in it.
    pub viewport: (f32, f32),
    pub scroll: f32,
    /// The marks at the ends that say more dots are out of view.
    pub more_before: f32,
    pub more_after: f32,
    /// What a screen reader says.
    pub label: String,
}

/// One tile of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// What a list of tiles keys it by.
    pub id: String,
    /// The slot's left edge and width in the row, and how far the tile is moved from it.
    pub x: f32,
    pub slot: f32,
    pub shift: f32,
    /// How far the icon is still to slide into its slot while the tile comes or goes.
    pub slide: f32,
    pub opacity: f32,
    pub scale: f32,
    pub plate: Plate,
    /// The ring that says dropping an app here makes a folder: its opacity, 0 when it is not drawn.
    pub ring: f32,
    pub body: Body,
    pub indicators: Indicators,
    pub name: String,
    pub description: String,
}

/// The row of tiles in the dock's surface.
#[derive(Clone, Debug, PartialEq)]
pub struct DockStrip {
    /// The icon size.
    pub icon: f32,
    /// The tile's side: the icon with 8 px round it.
    pub item: f32,
    /// The surface's size.
    pub width: f32,
    pub height: f32,
    /// Where the row starts along the surface.
    pub origin: f32,
    pub tiles: Vec<Tile>,
    /// The divider between the sections: where its centre is along the row, and its opacity.
    pub divider: Option<(f32, f32)>,
    /// The accent of the colour scheme's, for the active dot, the ring and the badges.
    pub accent: Option<Color>,
}

/// The pieces of the surface's material, in plain numbers: what a host draws as node effects (`Dock.qml:1966-1996`).
#[derive(Clone, Debug, PartialEq)]
pub struct DockChrome {
    /// The corner radius: `Theme.shellRadius`.
    pub radius: f32,
    /// The fill: [`DeskPaint::Bar`], translucent, or flat and opaque. The picture holds it ([`filled_dock_strip`]).
    pub surface: [u8; 4],
    /// The 1 px line just inside the edge.
    pub outline: [u8; 4],
    /// The 1 px stroke just outside it.
    pub outer_outline: [u8; 4],
    /// Whether the compositor blurs what is behind the surface under its corners.
    pub blur: bool,
}

impl DockChrome {
    pub fn of(tokens: &Tokens) -> Self {
        let bytes = |colour: Color| [colour.r(), colour.g(), colour.b(), colour.a()];
        Self {
            radius: Desk::SHELL_RADIUS,
            surface: bytes(DeskPaint::Bar.color(tokens)),
            outline: bytes(DeskPaint::Outline.color(tokens)),
            outer_outline: bytes(DeskPaint::OuterOutline.color(tokens)),
            blur: !tokens.reduce_transparency,
        }
    }
}

/// The strip of tiles `strip` describes. Wrap it in [`desktop_scope`](super::desktop_scope).
pub fn dock_strip(strip: DockStrip) -> DockStrip {
    strip
}

/// The strip on the surface's fill ([`DockChrome::surface`]) in the surface's corners. The fill is in the picture, so that it is
/// there whichever effects the renderer draws for the node: the host adds the outlines and the blur behind it.
pub fn filled_dock_strip(strip: DockStrip) -> FilledDockStrip {
    FilledDockStrip { strip }
}

/// See [`filled_dock_strip`].
#[derive(Clone, PartialEq)]
pub struct FilledDockStrip {
    strip: DockStrip,
}

impl Component for FilledDockStrip {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .width(Size::px(self.strip.width))
            .height(Size::px(self.strip.height))
            .tw(
                &tokens,
                &[
                    rounded_px(Desk::SHELL_RADIUS),
                    fill(DeskPaint::Bar.color(&tokens)),
                ],
            )
            .child(self.strip.clone())
    }
}

impl Component for DockStrip {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let divider = self.divider.map(|(centre, opacity)| {
            let half = self.item / 2.0;
            rect()
                .position(
                    Position::new_absolute()
                        .left(self.origin + centre - 0.5)
                        .top((self.height - self.item / 2.0) / 2.0),
                )
                .width(Size::px(DIVIDER))
                .height(Size::px(half))
                .tw(
                    &tokens,
                    &[
                        rounded_px(DIVIDER / 2.0),
                        fill(DeskPaint::Outline.color(&tokens)),
                    ],
                )
                .opacity(opacity)
        });
        let pad = (self.height - self.item) / 2.0;
        rect()
            .component("DockStrip")
            .width(Size::px(self.width))
            .height(Size::px(self.height))
            .maybe_child(divider)
            .children(self.tiles.iter().map(|tile| {
                let left =
                    self.origin + tile.x + (tile.slot - self.item) / 2.0 + tile.shift + tile.slide;
                rect()
                    .key(tile.id.clone())
                    .position(Position::new_absolute().left(left).top(pad))
                    .width(Size::px(self.item))
                    .height(Size::px(self.item))
                    .child(DockTile {
                        tile: tile.clone(),
                        icon: self.icon,
                        item: self.item,
                        radius: (Desk::SHELL_RADIUS - pad).max(0.0),
                        accent: self.accent,
                    })
                    .into_element()
            }))
    }
}

/// One tile, drawn square in its own box.
#[derive(Clone, PartialEq)]
struct DockTile {
    tile: Tile,
    icon: f32,
    item: f32,
    radius: f32,
    accent: Option<Color>,
}

/// A badge is a circle 24 px across (`Theme.dockBadgeSize`).
const BADGE: f32 = 24.0;

/// How far the icon is cut away round a badge (`DockBadge.cutoutMargin`: `max(1, round(2 * sizeRatio))`).
const CUT_OUT_MARGIN: f32 = 2.0;

/// The icon's drop shadow, as `MultiEffect { shadowEnabled, shadowBlur: 0.28, shadowVerticalOffset: 1.2, shadowColor:
/// Theme.contentShadow }` draws it (`AppIcon.qml:33-39`): black at 34 %, 1.2 px down. Qt does not blur it with one Gaussian: the
/// shadow is the icon's alpha mixed from the unblurred picture and three progressively blurred copies of it, in weights set by
/// `shadowBlur`, and of that mix 32 % is the shape as it is and the rest is close to a Gaussian of 2.56 px. The derivation, with
/// Qt's source, is in `design/surfaces/dock.md`.
pub const ICON_SHADOW: SilhouetteShadow = SilhouetteShadow {
    x: 0.0,
    y: 1.2,
    sigma: 2.56,
    sharp: 0.3197,
    colour: Color::from_argb(87, 0, 0, 0),
};

/// How many layers over the tile's other nodes a badge is painted. Freya paints by depth first and tree order second, so a node
/// nested deeper than the badge (the icon's own tile, and the glyph in it, are three and four levels down the tile) would be
/// painted over it. In `AppIcon.qml` the badges are siblings after the image and so are above it: this puts them above whatever
/// the image is made of.
const BADGE_LAYER: i16 = 8;

impl Component for DockTile {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let accent = self.accent.unwrap_or_else(|| Paint::Accent.color(&tokens));
        let tile = &self.tile;
        let plate = match tile.plate {
            Plate::Clear => None,
            Plate::Active => Some(DeskPaint::Elevated),
            Plate::Hover => Some(DeskPaint::Hover),
            Plate::Pressed => Some(DeskPaint::Pressed),
        };
        let plate_fill = |colour: Option<Color>| {
            let plate = rect()
                .position(Position::new_absolute().left(0.0).top(0.0))
                .width(Size::px(self.item))
                .height(Size::px(self.item))
                .tw(&tokens, &[rounded_px(self.radius)]);
            match colour {
                Some(colour) => plate.tw(&tokens, &[fill(colour)]),
                None => plate,
            }
        };
        let ring = (tile.ring > 0.0).then(|| {
            plate_fill(None)
                .tw(&tokens, &[ring_of(accent)])
                .opacity(tile.ring)
        });
        let body = match &tile.body {
            Body::App(app) => app_element(app, self.icon, self.item, accent, &tokens),
            Body::Folder(folder) => folder_element(folder, self.item, &tokens),
        };
        let indicators = indicators_at(
            &tile.indicators,
            (self.item - tile.indicators.width) / 2.0,
            self.item + 3.0 - 8.0,
            accent,
            &tokens,
        );
        rect()
            .component("DockTile")
            .width(Size::px(self.item))
            .height(Size::px(self.item))
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(tile.name.clone())
            .opacity(tile.opacity)
            .scale(tile.scale)
            .child(plate_fill(plate.map(|plate| plate.color(&tokens))))
            .maybe_child(ring)
            .child(body)
            .child(indicators)
    }
}

/// A box at `left`, `top` inside its tile, `width` by `height`.
pub(super) fn at(left: f32, top: f32, width: f32, height: f32) -> Rect {
    rect()
        .position(Position::new_absolute().left(left).top(top))
        .width(Size::px(width))
        .height(Size::px(height))
}

fn badge(
    tokens: &Tokens,
    left: f32,
    top: f32,
    opacity: f32,
    colour: Color,
    content: impl IntoElement,
    wide: Option<f32>,
) -> Rect {
    let width = wide.unwrap_or(BADGE).max(BADGE);
    at(left, top, width, BADGE)
        .layer(Layer::Relative(BADGE_LAYER))
        .tw(tokens, &[rounded_px(BADGE / 2.0), fill(colour), center()])
        .opacity(opacity)
        .child(content)
}

fn app_element(app: &AppBody, icon: f32, item: f32, accent: Color, tokens: &Tokens) -> Rect {
    let margin = (item - icon) / 2.0;
    let body_height = if app.label.is_some() && app.show_icon {
        icon - 16.0
    } else {
        icon
    };
    let badges = &app.badges;
    let icon_right = margin + icon;
    let icon_bottom = margin + icon;
    // Each badge's box and how visible it is, in the tile's coordinates: what the icon is cut round and where the badges are.
    let wide = (f32::from(i64::from(badges.notifications.0.max(1)).to_string().len() as u16) * 8.0
        + 12.0)
        .max(BADGE);
    let spots = [
        (
            badges.notifications.1,
            icon_right - wide + 4.0,
            margin - 4.0,
            wide,
        ),
        (
            badges.audio,
            icon_right - BADGE + 4.0,
            icon_bottom - BADGE + 4.0,
            BADGE,
        ),
        (badges.failure, margin, icon_bottom - BADGE, BADGE),
        (badges.pin, margin - 4.0, margin - 4.0, BADGE),
        (badges.steam, margin - 4.0, margin - 4.0, BADGE),
    ];
    let image = (app.show_icon).then(|| {
        let mut face = app_icon(app.icon.clone(), IconSize::App).edge(body_height.min(icon));
        if app.effects {
            face = face.shadow(ICON_SHADOW).cut_outs(
                spots
                    .iter()
                    .filter(|(strength, ..)| *strength > 0.0)
                    .map(|(strength, left, top, width)| CutOut {
                        x: left - margin - CUT_OUT_MARGIN,
                        y: top - margin - CUT_OUT_MARGIN,
                        width: width + CUT_OUT_MARGIN * 2.0,
                        height: BADGE + CUT_OUT_MARGIN * 2.0,
                        radius: BADGE / 2.0 + CUT_OUT_MARGIN,
                        strength: *strength,
                    })
                    .collect(),
            );
            if app.faded {
                face = face.desaturate(1.0);
            }
        }
        at(margin, margin, icon, body_height.max(0.0))
            .opacity(if app.faded { 0.5 } else { 1.0 })
            .child(face)
    });
    let text = app.label.as_ref().map(|words| {
        let height = if app.show_icon { 16.0 } else { icon };
        at(margin, margin + icon - height, icon, height)
            .tw(tokens, &[center()])
            .child(
                DESK_CAPTION
                    .in_ink(Ink::Desk(DeskPaint::Text))
                    .label(tokens, words.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
    });
    let notification = (badges.notifications.1 > 0.0).then(|| {
        let count = i64::from(badges.notifications.0.max(1));
        let wide = (f32::from(count.to_string().len() as u16) * 8.0 + 12.0).max(BADGE);
        badge(
            tokens,
            icon_right - wide + 4.0,
            margin - 4.0,
            badges.notifications.1,
            DeskPaint::NotificationBadge.color(tokens),
            animated_count(count),
            Some(wide),
        )
    });
    // The audio badge and the pin preview are in the colour of the application's icon (`AppIcon.qml:124`, `Dock.qml:2327`),
    // sampled only while one of them shows.
    let icon_colours = (badges.audio > 0.0 || badges.pin > 0.0).then(|| {
        super::prefetch_icon_accent(&app.icon);
        icon_accent(&app.icon, DeskPaint::Elevated.color(tokens), accent)
    });
    let audio = icon_colours.filter(|_| badges.audio > 0.0).map(|colours| {
        badge(
            tokens,
            icon_right - BADGE + 4.0,
            icon_bottom - BADGE + 4.0,
            badges.audio,
            colours.color,
            symbolic_icon("audio-volume-high-symbolic").colour(colours.foreground),
            None,
        )
    });
    let failure = (badges.failure > 0.0).then(|| {
        badge(
            tokens,
            margin,
            icon_bottom - BADGE,
            badges.failure,
            DeskPaint::Danger.color(tokens),
            symbolic_icon("dialog-warning-symbolic").colour(DeskPaint::BadgeInk.color(tokens)),
            None,
        )
    });
    let pin = icon_colours.filter(|_| badges.pin > 0.0).map(|colours| {
        badge(
            tokens,
            margin - 4.0,
            margin - 4.0,
            badges.pin,
            colours.color,
            symbolic_icon("view-pin-symbolic").colour(colours.foreground),
            None,
        )
    });
    // The Steam mark fills the badge's circle with the dock's own surface and shows the application's `steam` icon at the badge's size.
    let steam = (badges.steam > 0.0).then(|| {
        badge(
            tokens,
            margin - 4.0,
            margin - 4.0,
            badges.steam,
            DeskPaint::Bar.color(tokens),
            app_icon("steam", IconSize::App).edge(BADGE),
            None,
        )
    });
    rect()
        .position(Position::new_absolute().left(0.0).top(0.0))
        .width(Size::px(item))
        .height(Size::px(item))
        .maybe_child(image)
        .maybe_child(text)
        .maybe_child(steam)
        .maybe_child(notification)
        .maybe_child(audio)
        .maybe_child(failure)
        .maybe_child(pin)
}

/// A translucent fill composed over `base` when the surface is flat, as `Theme.surfaceColor` does.
pub(super) fn surface(colour: Color, base: Color, tokens: &Tokens) -> Color {
    if tokens.reduce_transparency {
        over(colour, base)
    } else {
        colour
    }
}

fn folder_element(folder: &FolderBody, item: f32, tokens: &Tokens) -> Rect {
    let size = folder.size;
    let base = DeskPaint::Popup.color(tokens);
    let colour = accent_for(&folder.color, tokens.scheme.is_dark());
    let tint = |alpha: f32| surface(colour.with_af32(alpha), base, tokens);
    let margin = (item - size) / 2.0;
    let radius = (size * 0.25).max(12.0);
    let opacity = folder.pulse.unwrap_or(1.0);
    let highlighted = folder.pulse.is_some();
    let border = if highlighted {
        surface(
            DeskPaint::Highlight.color(tokens).with_af32(0.48),
            base,
            tokens,
        )
    } else {
        tint(0.32)
    };
    let tile = at(margin, margin, size, size)
        .tw(
            tokens,
            &[
                rounded_px(radius),
                fill(tint(if folder.open { 0.38 } else { 0.28 })),
                edge_of(border),
            ],
        )
        .opacity(opacity);
    let columns = folder.columns.max(1);
    let cells = folder.minis.len() + usize::from(folder.more > 0);
    let inset = size * 0.1;
    let gap = (size * 0.05).max(2.0);
    let cell = (size - inset * 2.0 - gap * (columns as f32 - 1.0)) / columns as f32;
    let spare = columns as f32 - cells.div_ceil(columns) as f32;
    let place = |index: usize| {
        (
            margin + inset + (index % columns) as f32 * (cell + gap),
            margin + inset + ((index / columns) as f32 + spare / 2.0) * (cell + gap),
        )
    };
    let cell_radius = (cell * 0.24).max(3.0);
    let white = |alpha: f32| {
        surface(
            DeskPaint::Highlight.color(tokens).with_af32(alpha),
            base,
            tokens,
        )
    };
    let minis = (!folder.open).then(|| {
        folder.minis.iter().enumerate().map(|(index, mini)| {
            let (left, top) = place(index);
            let plate = mini.active.then(|| {
                at(left - 1.0, top - 1.0, cell + 2.0, cell + 2.0)
                    .tw(tokens, &[rounded_px(cell_radius), fill(white(0.26))])
            });
            rect()
                .maybe_child(plate)
                .child(
                    at(left, top, cell, cell)
                        .child(app_icon(mini.icon.clone(), IconSize::App).edge(cell)),
                )
                .into_element()
        })
    });
    let more = (!folder.open && folder.more > 0).then(|| {
        let (left, top) = place(folder.minis.len());
        let weight = DESK_TEXT_STRONG;
        let scale = (cell * 0.5).max(7.0) / weight.size.px();
        at(left, top, cell, cell)
            .tw(
                tokens,
                &[rounded_px(cell_radius), fill(white(0.18)), center()],
            )
            .child(weight.label_scaled(tokens, format!("+{}", folder.more.min(99)), scale))
    });
    let outside = (!folder.open)
        .then(|| folder.outside_active.clone())
        .flatten()
        .map(|icon| {
            at(margin + size - 19.0, margin - 4.0, 23.0, 23.0)
                .tw(
                    tokens,
                    &[rounded_px(8.0), fill(base), edge_of(colour), center()],
                )
                .child(app_icon(icon, IconSize::AppSmall).edge(17.0))
        });
    rect()
        .position(Position::new_absolute().left(0.0).top(0.0))
        .width(Size::px(item))
        .height(Size::px(item))
        .child(tile)
        .children(minis.into_iter().flatten())
        .maybe_child(more)
        .maybe_child(outside)
}

/// The strip of window dots under a tile or an app, its top left corner at (`left`, `top`) in the box it hangs in.
pub(super) fn indicators_at(
    strip: &Indicators,
    left: f32,
    top: f32,
    accent: Color,
    tokens: &Tokens,
) -> Rect {
    let width = strip.width;
    let holder = at(left, top, width.max(0.0), 8.0);
    if width <= 0.0 {
        return holder;
    }
    let muted = DeskPaint::Muted.color(tokens);
    let pill = strip.pill.map(|pill| {
        at((width - 16.0) / 2.0, 1.0, 16.0, 6.0)
            .tw(
                tokens,
                &[rounded_px(3.0), fill(accent.with_af32(pill.track))],
            )
            .opacity(pill.opacity)
            .child(
                at(pill.bar.0, pill.bar.2, pill.bar.1, pill.bar.3)
                    .tw(tokens, &[rounded_px(pill.bar.3 / 2.0), fill(accent)]),
            )
    });
    let dots = (strip.dots_opacity > 0.0 && !strip.dots.is_empty()).then(|| {
        let dots = strip.dots.iter().map(|dot| {
            let colour = mix(muted, accent, dot.mix);
            at(dot.x + strip.scroll, 0.0, dot.slot, 8.0)
                .opacity(dot.opacity)
                .scale(dot.scale)
                .child(
                    at((dot.slot - dot.width) / 2.0, 1.0, dot.width, 6.0)
                        .tw(tokens, &[rounded_px(3.0), fill(colour)]),
                )
                .into_element()
        });
        at(strip.viewport.0, 0.0, strip.viewport.1, 8.0)
            .tw(tokens, &[clip()])
            .opacity(strip.dots_opacity)
            .children(dots)
    });
    let mark = |left: f32, opacity: f32| {
        (opacity > 0.0).then(|| {
            at(left, 3.0, 2.0, 2.0)
                .tw(tokens, &[rounded_px(1.0), fill(muted)])
                .opacity(opacity)
        })
    };
    holder
        .a11y_alt(strip.label.clone())
        .maybe_child(pill)
        .maybe_child(dots)
        .maybe_child(mark(0.0, strip.more_before))
        .maybe_child(mark(width - 2.0, strip.more_after))
}
