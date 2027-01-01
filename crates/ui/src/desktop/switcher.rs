//! The window switcher's strip: `WindowSwitcher.qml`.
//!
//! A card for each window, in rows centred under one another: the window's icon and title over a
//! frame the size of the window's picture, the chosen card on a lit plate. The picture itself is
//! not drawn here: a host that has the live window (a Gnoblin `view` node) puts it over the
//! frame, and [`SwitcherLayout`] says where. A host that has none shows the application's icon
//! in the frame ([`SwitcherCard::placeholder`]).
//!
//! The geometry is plain data ([`switcher_layout`]), so a host places its pictures from the same
//! numbers the tree draws with. The card's chrome (corners, outline, shadow, blur) is
//! [`PopupChrome::overlay`](super::PopupChrome::overlay), drawn by the host as node effects, or
//! by the tree with [`ChromeDraw::Tree`].

use freya::prelude::*;

use super::accent::icon_accent;
use super::badge::{badge_cut, text_badge_width};
use super::paint;
use super::{ChromeDraw, popup_card};
use crate::app_icon::app_icon;
use crate::component::ComponentName;
use crate::icons::{Icon, icon};
use crate::motion::use_tween_curve;
use crate::style::desktop::{DESK_TEXT, DESK_TEXT_STRONG};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::Ink;

/// The room round the strip's grid, and round each card's content: `Theme.gap`
/// (`WindowSwitcher.qml:41`).
pub const CARD_PADDING: f32 = 8.0;
/// The gap between cards, in a row and between rows: `Theme.spaceSmall` (`:40`).
pub const GRID_GAP: f32 = 4.0;
/// The header's height: the icon size 16 and the gap (`:42`).
pub const HEADER_HEIGHT: f32 = 24.0;
/// The height a picture is drawn at when its window is as tall as it is wide enough for (`:46`).
pub const PREVIEW_BASE_HEIGHT: f32 = 120.0;
/// The widest a picture is (`:247`).
pub const PREVIEW_MAX_WIDTH: f32 = 320.0;
/// The narrowest a card is (`:254`).
pub const CARD_MIN_WIDTH: f32 = 124.0;
/// The wrap width when the output is not known (`:45`).
const GRID_WIDTH_UNKNOWN: f32 = 496.0;
/// The aspect of a window that reports no size (`:243`).
const UNKNOWN_ASPECT: f32 = 16.0 / 9.0;
/// The app icon in a card's header (`:604`); the one standing in for a missing picture is the app icon size (`:649`).
const HEADER_ICON: f32 = 24.0;
/// How strongly the stand-in icon shows (`:651`).
const PLACEHOLDER_OPACITY: f32 = 0.3;
/// The size of a badge on the header icon (`:605`).
const BADGE: f32 = 12.0;
/// How far the icon is cut away past a badge's edge (`DockBadge.cutoutMargin`: `max(1, round(2 * 12 / 24))` at the header's badge).
const CUT_OUT_MARGIN: f32 = 1.0;
/// The font size of the count in a badge (`AppIcon.qml` draws it at 8 px, below the type scale).
const COUNT_SIZE: f32 = 8.0;
/// How many layers over the icon's own nodes a badge is painted: the icon's effects may nest it deeper than its badges, which are
/// siblings after it (`desktop::dock`'s `BADGE_LAYER`).
const BADGE_LAYER: i16 = 8;

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SwitcherRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where one card is, and the frame of its picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardBox {
    /// The card, in the grid's pixels.
    pub card: SwitcherRect,
    /// The picture's frame, in the card's pixels: centred across the card, under the header.
    pub preview: SwitcherRect,
}

impl CardBox {
    /// The picture's frame in the grid's pixels.
    pub fn preview_in_grid(&self) -> SwitcherRect {
        SwitcherRect {
            x: self.card.x + self.preview.x,
            y: self.card.y + self.preview.y,
            ..self.preview
        }
    }

    /// The picture's frame in the strip's pixels: the grid is 8 px in from the strip's edge.
    pub fn preview_in_strip(&self) -> SwitcherRect {
        let grid = self.preview_in_grid();
        SwitcherRect {
            x: grid.x + CARD_PADDING,
            y: grid.y + CARD_PADDING,
            ..grid
        }
    }
}

/// The strip's geometry for a list of windows.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitcherLayout {
    /// One per window, in order.
    pub cards: Vec<CardBox>,
    /// The grid: the widest row by every row and the gaps between them.
    pub grid: (f32, f32),
}

impl SwitcherLayout {
    /// The strip's size: the grid and its 8 px on every side (`WindowSwitcher.qml:531-532`).
    pub fn size(&self) -> (f32, f32) {
        (
            self.grid.0 + 2.0 * CARD_PADDING,
            self.grid.1 + 2.0 * CARD_PADDING,
        )
    }
}

/// JavaScript's `Math.round`: halves go up.
fn round(value: f32) -> f32 {
    (value + 0.5).floor()
}

/// The widest a row may be: 40 % of the output less the strip's padding, at least 240
/// (`WindowSwitcher.qml:45`); 496 when no output is known.
pub fn grid_max_width(output_width: Option<f32>) -> f32 {
    match output_width {
        Some(width) => (round(width * 0.4) - CARD_PADDING * 2.0).max(240.0),
        None => GRID_WIDTH_UNKNOWN,
    }
}

/// The size of the picture's frame for a window of `size` (`previewSize`, `:245-252`): 120 px tall
/// at the window's aspect, at most 320 wide and at most a row less the card's padding.
fn preview_size(size: (f32, f32), grid_max: f32) -> (f32, f32) {
    let aspect = if size.0 > 0.0 && size.1 > 0.0 {
        size.0 / size.1
    } else {
        UNKNOWN_ASPECT
    };
    let width = (grid_max - CARD_PADDING * 2.0)
        .min(PREVIEW_MAX_WIDTH)
        .min(round(PREVIEW_BASE_HEIGHT * aspect))
        .max(1.0);
    (width, round(width / aspect).max(1.0))
}

/// Lays the cards out (`arrangeCards`, `:259-300`): in order into rows that wrap at `grid_max`, each row
/// centred, rows 4 px apart and as tall as their tallest card, then the whole grid trimmed to its
/// widest row. `sizes` are the windows' widths and heights; a window with none draws at 16:9.
pub fn switcher_layout(sizes: &[(f32, f32)], output_width: Option<f32>) -> SwitcherLayout {
    let grid_max = grid_max_width(output_width);
    struct Placed {
        index: usize,
        width: f32,
    }
    let previews: Vec<(f32, f32)> = sizes
        .iter()
        .map(|size| preview_size(*size, grid_max))
        .collect();
    let mut rows: Vec<(Vec<Placed>, f32, f32)> = Vec::new();
    let mut row: Vec<Placed> = Vec::new();
    let (mut row_width, mut row_height) = (0.0_f32, 0.0_f32);
    for (index, preview) in previews.iter().enumerate() {
        let width = (preview.0 + CARD_PADDING * 2.0).max(CARD_MIN_WIDTH);
        if !row.is_empty() && row_width + GRID_GAP + width > grid_max {
            rows.push((std::mem::take(&mut row), row_width, row_height));
            row_width = 0.0;
            row_height = 0.0;
        }
        row_width += if row.is_empty() { 0.0 } else { GRID_GAP } + width;
        row_height = row_height.max(card_height(preview.1));
        row.push(Placed { index, width });
    }
    if !row.is_empty() {
        rows.push((row, row_width, row_height));
    }
    let widest = rows.iter().map(|row| row.1).fold(0.0_f32, f32::max);
    let mut cards = vec![
        CardBox {
            card: SwitcherRect::default(),
            preview: SwitcherRect::default(),
        };
        sizes.len()
    ];
    let mut top = 0.0_f32;
    for (placed, width, height) in &rows {
        let mut left = (widest - width) / 2.0;
        for entry in placed {
            let preview = previews[entry.index];
            cards[entry.index] = CardBox {
                card: SwitcherRect {
                    x: left,
                    y: top,
                    width: entry.width,
                    height: card_height(preview.1),
                },
                preview: SwitcherRect {
                    x: (entry.width - preview.0) / 2.0,
                    y: CARD_PADDING + HEADER_HEIGHT + GRID_GAP,
                    width: preview.0,
                    height: preview.1,
                },
            };
            left += entry.width + GRID_GAP;
        }
        top += height + GRID_GAP;
    }
    SwitcherLayout {
        cards,
        grid: (widest, (top - GRID_GAP).max(0.0)),
    }
}

/// A card's height: the header, the picture, the padding twice and the gap between them
/// (`cardHeightFor`, `:256-258`).
fn card_height(preview: f32) -> f32 {
    HEADER_HEIGHT + preview + CARD_PADDING * 2.0 + GRID_GAP
}

/// What a card says about its window.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitcherCard {
    /// The window's title, or its application's name.
    pub title: String,
    /// The application's icon name or path.
    pub icon: String,
    /// The application is playing sound (`AppIcon`'s audio badge).
    pub audio: bool,
    /// How many notifications the application has (`AppIcon`'s notification badge); 0 shows none.
    pub notifications: u32,
    /// Show the application's icon in the picture's frame, because the picture is not there (yet).
    pub placeholder: bool,
    /// The renderer draws icon effects (the dock's `AppBody::effects`): the icon is cut away round each badge, as `AppIcon.qml:67-100`
    /// masks it. Without them, the flat palette, the badge covers the icon's pixels.
    pub effects: bool,
}

impl SwitcherCard {
    /// A card for a window titled `title` of the application whose icon is `icon`.
    pub fn new(title: impl Into<String>, icon: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            icon: icon.into(),
            audio: false,
            notifications: 0,
            placeholder: false,
            effects: false,
        }
    }

    /// Looks up the files of the two icons a card draws for the icon `icon` (the header's, and the stand-in's in the picture's
    /// frame), so that the first strip with a card of that icon draws them and not an empty tile. It reads directories: call it
    /// on a worker, never on the thread that draws.
    pub fn warm_icon(icon: &str) {
        crate::app_icon::warm(icon, IconSize::Large);
        crate::app_icon::warm(icon, IconSize::App);
    }
}

/// The strip, drawn by the tree: the cards of `layout` and the lit plate under `selected`.
/// `on_pick` hears the index of a card pressed with the primary button.
pub fn window_switcher(
    cards: Vec<SwitcherCard>,
    layout: SwitcherLayout,
    selected: usize,
) -> WindowSwitcher {
    WindowSwitcher {
        cards,
        layout,
        selected,
        draw: ChromeDraw::Host,
        animated: true,
        on_pick: EventHandler::new(|_: usize| {}),
    }
}

/// See [`window_switcher`].
#[derive(PartialEq)]
pub struct WindowSwitcher {
    cards: Vec<SwitcherCard>,
    layout: SwitcherLayout,
    selected: usize,
    draw: ChromeDraw,
    animated: bool,
    on_pick: EventHandler<usize>,
}

impl WindowSwitcher {
    /// Who draws the card's corners, outlines and shadow: the host by default.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// Whether a change of the chosen card fades the plate over 80 ms. The QML fades only while the
    /// strip is shown, so the first frame has the plate in place.
    pub fn animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }

    /// Runs with a card's index when it is pressed with the primary button.
    pub fn on_pick(mut self, on_pick: impl Into<EventHandler<usize>>) -> Self {
        self.on_pick = on_pick.into();
        self
    }
}

impl Component for WindowSwitcher {
    fn render(&self) -> impl IntoElement {
        let grid = rect()
            .component("WindowSwitcherGrid")
            // ui-lint: allow(the grid is as big as its cards need)
            .width(Size::px(self.layout.grid.0))
            .height(Size::px(self.layout.grid.1))
            .children(self.cards.iter().enumerate().map(|(index, card)| {
                let place = self.layout.cards[index];
                let on_pick = self.on_pick.clone();
                CardView {
                    card: card.clone(),
                    place,
                    selected: index == self.selected,
                    animated: self.animated,
                    on_press: EventHandler::new(move |_: ()| on_pick.call(index)),
                }
                .into_element()
            }));
        popup_card(grid)
            .draw(self.draw)
            .surface(DeskPaint::Overlay)
            .inset(Space::new(CARD_PADDING, CARD_PADDING))
            .width_px(self.layout.size().0)
            .into_element()
    }
}

/// One card: the plate, the header and the picture's frame.
#[derive(PartialEq)]
struct CardView {
    card: SwitcherCard,
    place: CardBox,
    selected: bool,
    animated: bool,
    on_press: EventHandler<()>,
}

impl Component for CardView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ms = if self.animated {
            DeskMotion::Quick.duration(&tokens) * 2 / 3
        } else {
            0
        };
        // The selection plate: the hover colour, 80 ms out cubic (`WindowSwitcher.qml:579,584-591`).
        let plate = use_tween_curve(if self.selected { 1.0 } else { 0.0 }, ms, Curve::OutCubic);
        let place = self.place;
        let press = self.on_press.clone();
        let header = rect()
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), gap(S2), w_full()],
            )
            // ui-lint: allow(the header is as tall as the QML's row)
            .height(Size::px(HEADER_HEIGHT))
            .child(header_icon(&self.card, &tokens))
            .child(
                rect().width(Size::flex(1.0)).child(
                    DESK_TEXT
                        .label(&tokens, self.card.title.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            );
        let frame = rect()
            .position(
                Position::new_absolute()
                    .left(place.preview.x - CARD_PADDING)
                    .top(place.preview.y - CARD_PADDING),
            )
            // ui-lint: allow(the frame is the picture's size)
            .width(Size::px(place.preview.width))
            .height(Size::px(place.preview.height))
            .tw(
                &tokens,
                &[
                    rounded(Radius::Bar),
                    bg(paint(DeskPaint::Background)),
                    clip(),
                    center(),
                ],
            )
            .maybe_child(self.card.placeholder.then(|| {
                rect()
                    .opacity(PLACEHOLDER_OPACITY)
                    .child(app_icon(self.card.icon.clone(), IconSize::App))
            }));
        rect()
            .component("SwitcherCard")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.card.title.clone())
            .position(
                Position::new_absolute()
                    .left(place.card.x)
                    .top(place.card.y),
            )
            // ui-lint: allow(a card is as big as its picture needs)
            .width(Size::px(place.card.width))
            .height(Size::px(place.card.height))
            .on_pointer_down(move |event: Event<PointerEventData>| {
                if event.button() == Some(MouseButton::Left) {
                    event.stop_propagation();
                    press.call(());
                }
            })
            .child(
                rect()
                    .position(Position::new_absolute().left(0.0).top(0.0))
                    // ui-lint: allow(the plate fills the card)
                    .width(Size::px(place.card.width))
                    .height(Size::px(place.card.height))
                    .opacity(plate)
                    .tw(
                        &tokens,
                        &[
                            rounded_by(Radius::Overlay, -CARD_PADDING),
                            bg(paint(DeskPaint::Hover)),
                        ],
                    ),
            )
            .child(
                rect()
                    .position(Position::new_absolute().left(0.0).top(0.0))
                    // ui-lint: allow(the content fills the card inside its padding)
                    .width(Size::px(place.card.width))
                    .height(Size::px(place.card.height))
                    .tw(&tokens, &[p(S2)])
                    .child(header)
                    .child(frame),
            )
    }
}

/// The header's icon with its badges (`AppIcon.qml:114-140`).
fn header_icon(card: &SwitcherCard, tokens: &crate::theme::Tokens) -> Element {
    let size = IconSize::Large.px().max(HEADER_ICON);
    let notification = (card.notifications > 0).then(|| {
        let text = count_text(card.notifications);
        rect()
            .position(
                Position::new_absolute()
                    .right(-GRID_GAP / 2.0)
                    .top(-GRID_GAP / 2.0),
            )
            .tw(
                tokens,
                &[
                    center(),
                    rounded(Radius::Pill),
                    bg(paint(DeskPaint::NotificationBadge)),
                ],
            )
            // ui-lint: allow(a badge is 12 px high and as wide as its count)
            .height(Size::px(BADGE))
            .min_width(Size::px(BADGE))
            .layer(Layer::Relative(BADGE_LAYER))
            .child(
                DESK_TEXT_STRONG
                    .in_ink(Ink::OnDanger)
                    .label(tokens, text)
                    // ui-lint: allow(the count is 8 px, below the type scale: AppIcon.qml draws it so)
                    .font_size(COUNT_SIZE)
                    .max_lines(1),
            )
    });
    // The badge is in the colour of the application's icon and carries the ink that reads on it (`AppIcon.qml:124-125`,
    // `color: root.accentColor`, `foreground: root.accentForeground`); the desktop's accent stands in until the icon is read.
    let audio = card.audio.then(|| {
        super::prefetch_icon_accent(&card.icon);
        let colours = icon_accent(
            &card.icon,
            DeskPaint::Elevated.color(tokens),
            Paint::Accent.color(tokens),
        );
        rect()
            .position(
                Position::new_absolute()
                    .right(-GRID_GAP / 2.0)
                    .bottom(-GRID_GAP / 2.0),
            )
            .tw(
                tokens,
                &[center(), rounded(Radius::Pill), fill(colours.color)],
            )
            // ui-lint: allow(a badge is 12 px)
            .width(Size::px(BADGE))
            .height(Size::px(BADGE))
            .layer(Layer::Relative(BADGE_LAYER))
            .child(icon(
                Icon::AudioVolumeHigh,
                IconSize::Mark,
                colours.foreground,
            ))
    });
    let mut face = app_icon(card.icon.clone(), IconSize::Large);
    let mut cuts = Vec::new();
    if card.effects {
        let (edge, lift) = (size + GRID_GAP / 2.0, -GRID_GAP / 2.0);
        if card.notifications > 0 {
            let wide = count_width(card.notifications);
            cuts.push(badge_cut(
                (edge - wide, lift),
                (wide, BADGE),
                CUT_OUT_MARGIN,
                1.0,
            ));
        }
        if card.audio {
            cuts.push(badge_cut(
                (edge - BADGE, edge - BADGE),
                (BADGE, BADGE),
                CUT_OUT_MARGIN,
                1.0,
            ));
        }
    }
    if !cuts.is_empty() {
        face = face.cut_outs(cuts);
    }
    rect()
        .component("SwitcherIcon")
        // ui-lint: allow(the icon slot is 24 px)
        .width(Size::px(size))
        .height(Size::px(size))
        .child(face)
        .maybe_child(notification)
        .maybe_child(audio)
        .into_element()
}

/// The count a badge shows: "99+" past 99.
fn count_text(count: u32) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// How wide the count badge is: as wide as its drawn text, at least a circle.
fn count_width(count: u32) -> f32 {
    text_badge_width(
        &count_text(count),
        DESK_TEXT_STRONG,
        Some(COUNT_SIZE),
        0.0,
        BADGE,
    )
}
