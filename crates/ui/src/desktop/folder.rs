//! The dock's open folder: `DockFolderPopup.qml`.
//!
//! A [`FolderCardView`] is the inside of the card a folder opens: its name (a label that becomes a text field when it is renamed),
//! how many apps it holds, the button that shows the colours, the apps in pages of nine, the dots of the pages and, when the colour
//! button was pressed, the swatches and the Ungroup button. Like the strip of tiles ([`DockStrip`](super::DockStrip)) it is drawn
//! from numbers a host works out and animates (which cell the pointer is over, how far the page slid, how open the options are,
//! where the apps are in flight between the tile and the grid), so the frame is a function of its props. [`CardGeometry`] is where
//! everything sits, for the host that hit-tests the pointer and for the pixel tests.
//!
//! The card itself (its fill, outline and blur) is the host's, as a menu's is: [`FolderCardView::radius`] says how round.

use freya::prelude::*;

use crate::app_icon::app_icon;
use crate::component::ComponentName as _;
use crate::controls::text_field;
use crate::style::desktop::{DESK_CAPTION, DESK_HEADING, DESK_TEXT};
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::{Tokens, accent_for};
use crate::typography::Ink;

use super::dock::{Indicators, at, indicators_at, surface};

/// How many apps a page holds, and how many columns it has (`DockFolders.PAGE_SIZE`, `PAGE_COLUMNS`).
pub const PAGE_SIZE: usize = 9;
pub const COLUMNS: usize = 3;

/// The card's corner radius (`DockFolderPopup.qml:85`).
pub const RADIUS: f32 = 28.0;
const SIDE: f32 = 18.0;
const GRID_Y: f32 = 72.0;
const CONTROL: f32 = 36.0;
const OPTIONS_FULL: f32 = 92.0;
const SWATCH: f32 = 22.0;
const SWATCH_GAP: f32 = 6.0;
const REMOVE: f32 = 26.0;

/// A rectangle of the card: left, top, width, height.
pub type CardRect = (f32, f32, f32, f32);

/// Where everything of a card sits, from the dock's icon size, the apps on the shown page, the number of pages and how open the
/// options are (`DockFolderPopup.qml:23-45, 82-83`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardGeometry {
    /// The size of an app's icon in the grid: the dock's icon size from 44 to 64.
    pub icon: f32,
    /// How many pages the folder has.
    pub pages: usize,
    /// How many apps the shown page holds.
    pub shown: usize,
    /// How open the colour and ungroup options are: 0 to 1.
    pub options: f32,
}

impl CardGeometry {
    pub fn new(dock_icon: f32, pages: usize, shown: usize, options: f32) -> Self {
        Self {
            icon: dock_icon.clamp(44.0, 64.0),
            pages: pages.max(1),
            shown,
            options: options.clamp(0.0, 1.0),
        }
    }

    pub fn cell_width(&self) -> f32 {
        self.icon + 30.0
    }

    pub fn cell_height(&self) -> f32 {
        self.icon + 34.0
    }

    pub fn width(&self) -> f32 {
        self.cell_width() * COLUMNS as f32 + SIDE * 2.0
    }

    /// How many rows the grid has: three when the folder has pages, else as many as the apps need.
    pub fn rows(&self) -> usize {
        if self.pages > 1 {
            3
        } else {
            self.shown.div_ceil(COLUMNS).max(1)
        }
    }

    pub fn footer_y(&self) -> f32 {
        GRID_Y + self.rows() as f32 * self.cell_height() + 8.0
    }

    pub fn height(&self) -> f32 {
        self.footer_y() + if self.pages > 1 { 36.0 } else { 16.0 } + self.options * OPTIONS_FULL
    }

    /// The grid's box.
    pub fn grid(&self) -> CardRect {
        (
            SIDE,
            GRID_Y,
            self.cell_width() * COLUMNS as f32,
            self.rows() as f32 * self.cell_height(),
        )
    }

    /// A cell of the shown page, by its place in it: its top left corner in the card.
    pub fn cell(&self, index: usize) -> (f32, f32) {
        (
            SIDE + (index % COLUMNS) as f32 * self.cell_width(),
            GRID_Y + (index / COLUMNS) as f32 * self.cell_height(),
        )
    }

    /// Where an app's icon is in its cell: centred, 7 px down.
    pub fn icon_rect(&self, index: usize) -> CardRect {
        let (x, y) = self.cell(index);
        (
            x + (self.cell_width() - self.icon) / 2.0,
            y + 7.0,
            self.icon,
            self.icon,
        )
    }

    /// The cell under a point of the card, as an index into the whole folder, clamped to the grid (`dropIndexAt`).
    pub fn index_at(&self, x: f32, y: f32, page: usize, apps: usize) -> usize {
        let column = (((x - SIDE) / self.cell_width()).floor().max(0.0) as usize).min(COLUMNS - 1);
        let row = (((y - GRID_Y) / self.cell_height()).floor().max(0.0) as usize).min(2);
        (page * PAGE_SIZE + row * COLUMNS + column).min(apps)
    }

    /// The name's label, which becomes the field.
    pub fn name(&self) -> CardRect {
        (
            SIDE,
            14.0,
            self.width() - SIDE * 2.0 - CONTROL - 6.0,
            CONTROL,
        )
    }

    /// The line under the name: how many apps.
    pub fn count(&self) -> CardRect {
        (SIDE + 8.0, 52.0, self.width() - SIDE * 2.0 - 16.0, 16.0)
    }

    /// The button that shows the options.
    pub fn options_button(&self) -> CardRect {
        (self.width() - SIDE - CONTROL, 14.0, CONTROL, CONTROL)
    }

    /// The row of page dots.
    pub fn dots(&self) -> CardRect {
        let spacing = self.dot_spacing();
        let width = self.pages as f32 * 16.0 + (self.pages.saturating_sub(1)) as f32 * spacing;
        (
            (self.width() - width) / 2.0,
            self.footer_y() + 6.0,
            width,
            20.0,
        )
    }

    fn dot_spacing(&self) -> f32 {
        let pages = self.pages as f32;
        (9.0f32).min((self.width() - 56.0 - pages * 5.0) / (pages - 1.0).max(1.0))
    }

    /// The dot of a page.
    pub fn dot(&self, page: usize) -> CardRect {
        let (x, y, _, height) = self.dots();
        (
            x + page as f32 * (16.0 + self.dot_spacing()),
            y,
            16.0,
            height,
        )
    }

    /// Where the options start: the swatches' top.
    pub fn options_top(&self) -> f32 {
        self.footer_y() + if self.pages > 1 { 30.0 } else { 8.0 }
    }

    /// The swatch of a colour, by its place in the list.
    pub fn swatch(&self, index: usize) -> CardRect {
        (
            SIDE + index as f32 * (SWATCH + SWATCH_GAP),
            self.options_top(),
            SWATCH,
            SWATCH,
        )
    }

    /// The Ungroup button.
    pub fn ungroup(&self) -> CardRect {
        (SIDE, self.options_top() + 36.0, 120.0, 34.0)
    }

    /// The button that takes an app out of the folder, at the top right of its cell.
    pub fn remove(&self, index: usize) -> CardRect {
        let (x, y) = self.cell(index);
        (x + self.cell_width() - REMOVE - 2.0, y, REMOVE, REMOVE)
    }

    /// Whether a point is in the card, `margin` px beyond it counting (`cardContains`).
    pub fn contains(&self, x: f32, y: f32, margin: f32) -> bool {
        x >= -margin && x <= self.width() + margin && y >= -margin && y <= self.height() + margin
    }
}

/// How an app's plate reads (`DockFolderPopup.qml:620-622`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellPlate {
    #[default]
    Clear,
    /// The pointer is over the app.
    Hover,
    /// The app has the focus.
    Active,
    /// A drag would drop here.
    Drop,
}

/// One app of the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct CardCell {
    pub icon: String,
    pub name: String,
    pub plate: CellPlate,
    /// The keyboard's ring.
    pub focused: bool,
    /// The app is the one being dragged: it is drawn at 30 %.
    pub lifted: bool,
    pub indicators: Indicators,
    /// The "x" that takes it out shows, and whether the pointer is on it.
    pub remove: Option<bool>,
}

/// A page of the grid, moved sideways by `shift` while pages slide.
#[derive(Clone, Debug, PartialEq)]
pub struct CardPage {
    pub shift: f32,
    pub cells: Vec<CardCell>,
}

/// An icon drawn over the card: an app in flight between the dock's tile and the grid, or the one a drag carries.
#[derive(Clone, Debug, PartialEq)]
pub struct CardIcon {
    pub icon: String,
    /// Its top left corner and its side, in the card.
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub scale: f32,
    pub opacity: f32,
}

/// The name as a text field while it is renamed.
#[derive(Clone, PartialEq)]
pub struct Rename {
    pub value: State<String>,
    pub on_submit: EventHandler<String>,
    pub on_escape: EventHandler<()>,
}

/// What the card draws.
#[derive(Clone, PartialEq)]
pub struct FolderCardView {
    pub geometry: CardGeometry,
    pub name: String,
    pub rename: Option<Rename>,
    /// The name's plate: the pointer is on it.
    pub name_hover: bool,
    /// The line under the name; `strong` is the text colour, the muted one otherwise.
    pub count: String,
    pub count_strong: bool,
    /// The folder's colour, by its accent name.
    pub colour: String,
    pub options_hover: bool,
    pub pages: Vec<CardPage>,
    /// How many pages there are and which one is shown, for the dots.
    pub page: usize,
    pub swatches: Vec<String>,
    /// How far the apps have flown from the tile to the grid: 0 to 1. The icons and labels in the grid come in at the end.
    pub flight: f32,
    pub flying: Vec<CardIcon>,
    /// The icons a drag carries.
    pub carried: Vec<CardIcon>,
    /// Which of the options' buttons the pointer is on: a swatch, or Ungroup.
    pub options_target: Option<OptionsTarget>,
    pub ungroup_label: String,
}

/// Something in the options the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionsTarget {
    Swatch(usize),
    Ungroup,
}

/// The pieces of the card's material, in plain numbers: what a host draws as node effects (`DockFolderPopup.qml:80-91`).
#[derive(Clone, Debug, PartialEq)]
pub struct FolderChrome {
    /// The corner radius.
    pub radius: f32,
    /// The fill: [`DeskPaint::Popup`].
    pub surface: [u8; 4],
    /// The 1 px line just inside the edge: white at 11 % over the fill.
    pub outline: [u8; 4],
    /// The 1 px stroke just outside it.
    pub outer_outline: [u8; 4],
    /// Whether the compositor blurs what is behind the card.
    pub blur: bool,
}

impl FolderChrome {
    pub fn of(tokens: &Tokens) -> Self {
        let bytes = |colour: Color| [colour.r(), colour.g(), colour.b(), colour.a()];
        let popup = DeskPaint::Popup.color(tokens);
        Self {
            radius: RADIUS,
            surface: bytes(popup),
            outline: bytes(surface(
                DeskPaint::Highlight.color(tokens).with_af32(0.11),
                popup,
                tokens,
            )),
            outer_outline: bytes(DeskPaint::OuterOutline.color(tokens)),
            blur: !tokens.reduce_transparency,
        }
    }
}

/// The card `view` describes. Wrap it in [`desktop_scope`](super::desktop_scope).
pub fn folder_card(view: FolderCardView) -> FolderCardView {
    view
}

impl Component for FolderCardView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let geometry = self.geometry;
        let popup = DeskPaint::Popup.color(&tokens);
        let colour = accent_for(&self.colour, tokens.scheme.is_dark());
        let hover = DeskPaint::Hover.color(&tokens);
        let rect_at = |(left, top, width, height): CardRect| at(left, top, width, height);
        let text_ink = Ink::Desk(DeskPaint::Text);

        let name_plate = (self.name_hover || self.rename.is_some())
            .then(|| rect_at(geometry.name()).tw(&tokens, &[rounded_px(8.0), fill(hover)]));
        let name_rect = geometry.name();
        let name = match &self.rename {
            Some(rename) => rect_at(name_rect)
                .tw(&tokens, &[center()])
                .child(
                    text_field(rename.value, rename.on_submit.clone())
                        .flat()
                        .autofocus()
                        .select_all_on_open()
                        .on_escape(rename.on_escape.clone())
                        .display(DESK_HEADING, TextAlign::Left)
                        .fill_width(),
                )
                .into_element(),
            None => rect_at((
                name_rect.0 + 8.0,
                name_rect.1,
                name_rect.2 - 16.0,
                name_rect.3,
            ))
            // Left, 8 px in, and in the middle of the row's height: `x: 8` and `verticalCenter` (`DockFolderPopup.qml:472-482`).
            .tw(&tokens, &[justify(Align::Center)])
            .child(
                DESK_HEADING
                    .label(&tokens, self.name.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
            .into_element(),
        };
        let count = rect_at(geometry.count()).child(
            DESK_CAPTION
                .in_ink(if self.count_strong {
                    text_ink
                } else {
                    Ink::Desk(DeskPaint::Muted)
                })
                .label(&tokens, self.count.clone())
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        );
        let options_plate = self.options_hover.then(|| {
            rect_at(geometry.options_button()).tw(&tokens, &[rounded_px(8.0), fill(hover)])
        });
        let swatch = at((CONTROL - 22.0) / 2.0, (CONTROL - 22.0) / 2.0, 22.0, 22.0).tw(
            &tokens,
            &[
                rounded_px(11.0),
                fill(colour),
                edge_of(surface(
                    DeskPaint::Highlight.color(&tokens).with_af32(0.25),
                    colour,
                    &tokens,
                )),
            ],
        );
        let grid_box = geometry.grid();
        let grid = at(grid_box.0, grid_box.1, grid_box.2, grid_box.3)
            .tw(&tokens, &[clip()])
            .children(self.pages.iter().map(|page| {
                self.page_element(page, &tokens, popup, colour)
                    .into_element()
            }));
        let dots = (geometry.pages > 1).then(|| {
            let (x, y, width, height) = geometry.dots();
            at(x, y, width, height).children((0..geometry.pages).map(|page| {
                let current = page == self.page;
                let side = if current { 7.0 } else { 5.0 };
                at(geometry.dot(page).0 - x, 0.0, 16.0, height)
                    .tw(&tokens, &[center()])
                    .child(
                        rect()
                            .tw(
                                &tokens,
                                &[
                                    rounded_px(side / 2.0),
                                    fill(if current {
                                        DeskPaint::Text.color(&tokens)
                                    } else {
                                        DeskPaint::Muted.color(&tokens)
                                    }),
                                ],
                            )
                            .width(Size::px(side))
                            .height(Size::px(side))
                            .opacity(if current { 1.0 } else { 0.65 }),
                    )
                    .into_element()
            }))
        });
        let options_view = (geometry.options > 0.0).then(|| {
            let top = geometry.options_top();
            let height = geometry.options * OPTIONS_FULL;
            let swatches = self.swatches.iter().enumerate().map(|(index, name)| {
                let (x, y, width, _) = geometry.swatch(index);
                let current = *name == self.colour;
                let mut utils = vec![
                    rounded_px(11.0),
                    fill(accent_for(name, tokens.scheme.is_dark())),
                ];
                if current || self.options_target == Some(OptionsTarget::Swatch(index)) {
                    utils.push(ring_of(DeskPaint::Text.color(&tokens)));
                }
                at(x - SIDE, y - top, width, width)
                    .tw(&tokens, &utils)
                    .into_element()
            });
            let (ux, uy, uw, uh) = geometry.ungroup();
            let ungroup_fill = if self.options_target == Some(OptionsTarget::Ungroup) {
                hover
            } else {
                DeskPaint::Elevated.color(&tokens)
            };
            at(SIDE, top, geometry.width() - SIDE * 2.0, height)
                .tw(&tokens, &[clip()])
                .opacity(geometry.options)
                .children(swatches)
                .child(
                    at(ux - SIDE, uy - top, uw, uh)
                        .tw(&tokens, &[rounded_px(8.0), fill(ungroup_fill), center()])
                        .child(
                            DESK_TEXT
                                .label(&tokens, self.ungroup_label.clone())
                                .max_lines(1),
                        ),
                )
        });
        let icon_of = |icon: &CardIcon| {
            at(icon.x, icon.y, icon.size, icon.size)
                .opacity(icon.opacity)
                .scale(icon.scale)
                .child(app_icon(icon.icon.clone(), IconSize::App).edge(icon.size))
                .into_element()
        };
        rect()
            .component("FolderCard")
            .width(Size::px(geometry.width()))
            .height(Size::px(geometry.height()))
            .maybe_child(name_plate)
            .child(name)
            .child(count)
            .maybe_child(options_plate)
            .child(rect_at(geometry.options_button()).child(swatch))
            .child(grid)
            .maybe_child(dots)
            .maybe_child(options_view)
            .children(self.flying.iter().map(icon_of))
            .children(self.carried.iter().map(icon_of))
            .a11y_alt(format!("{}, folder", self.name))
    }
}

impl FolderCardView {
    fn page_element(&self, page: &CardPage, tokens: &Tokens, popup: Color, colour: Color) -> Rect {
        let geometry = self.geometry;
        let ready = self.flight >= 1.0;
        let grid = geometry.grid();
        let tint = |alpha: f32| surface(colour.with_af32(alpha), popup, tokens);
        let hover = DeskPaint::Hover.color(tokens);
        at(page.shift, 0.0, grid.2, grid.3).children(page.cells.iter().enumerate().map(
            |(index, cell)| {
                let (x, y) = geometry.cell(index);
                let (x, y) = (x - SIDE, y - GRID_Y);
                let width = geometry.cell_width();
                let plate_size = geometry.icon + 14.0;
                let plate_fill = match cell.plate {
                    CellPlate::Drop => Some(tint(0.30)),
                    CellPlate::Active => Some(tint(0.18)),
                    CellPlate::Hover => Some(tint(0.10)),
                    CellPlate::Clear => None,
                };
                let mut utils = vec![rounded_px(17.0)];
                if let Some(plate_fill) = plate_fill {
                    utils.push(fill(plate_fill));
                }
                if cell.focused {
                    utils.push(ring_of(Paint::Accent.color(tokens)));
                } else if cell.plate == CellPlate::Active {
                    utils.push(edge_of(tint(0.52)));
                }
                let plate =
                    at((width - plate_size) / 2.0, 0.0, plate_size, plate_size).tw(tokens, &utils);
                let lift = if cell.lifted { 0.3 } else { 1.0 };
                let icon = ready.then(|| {
                    at(
                        (width - geometry.icon) / 2.0,
                        7.0,
                        geometry.icon,
                        geometry.icon,
                    )
                    .opacity(lift)
                    .child(app_icon(cell.icon.clone(), IconSize::App).edge(geometry.icon))
                });
                let label_opacity = ((self.flight - 0.7) * 3.0).clamp(0.0, 0.9) * lift;
                let name = at(1.0, geometry.icon + 18.0, width - 2.0, 16.0)
                    .tw(tokens, &[center()])
                    .opacity(label_opacity)
                    .child(
                        DESK_CAPTION
                            .in_ink(Ink::Desk(DeskPaint::Text))
                            .label(tokens, cell.name.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    );
                let dots = (cell.indicators.width > 0.0).then(|| {
                    rect()
                        .opacity(((self.flight - 0.75) * 4.0).clamp(0.0, 1.0))
                        .child(indicators_at(
                            &cell.indicators,
                            (width - cell.indicators.width) / 2.0,
                            geometry.icon + 12.0,
                            Paint::Accent.color(tokens),
                            tokens,
                        ))
                });
                let remove = cell.remove.map(|on| {
                    let mut utils = vec![rounded_px(8.0), center()];
                    if on {
                        utils.push(fill(hover));
                    }
                    at(width - REMOVE - 2.0, 0.0, REMOVE, REMOVE)
                        .tw(tokens, &utils)
                        .child(DESK_TEXT.label(tokens, "\u{d7}"))
                });
                at(x, y, width, geometry.cell_height())
                    .a11y_alt(cell.name.clone())
                    .child(plate)
                    .maybe_child(icon)
                    .child(name)
                    .maybe_child(dots)
                    .maybe_child(remove)
                    .into_element()
            },
        ))
    }
}
