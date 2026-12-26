//! The file preview of the launcher: `SearchPreview.qml`.
//!
//! A 480 px card of five bands: a 52 px header (the file's icon, its name, its type and size), a viewport that shows the
//! file (a spinner while it loads, a message when it cannot be shown, its pages, or its text), a 32 px toolbar (what is in view,
//! the background switch and the zoom buttons) and a table of facts that folds away. The pane draws what it is given and
//! reports presses; the owner asks the preview worker for the file, keeps the zoom and chooses which pages to rasterise.
//!
//! The background is `#222222` in the dark and `#f4f4f4` in the light, as `SearchPreview.qml:256` has it, with the 128 px noise
//! tile of that scheme repeated over it (`:260-278`); the two tiles cross-fade when the switch is pressed.

use std::sync::Arc;

use freya::prelude::*;

use crate::component::ComponentName;

use super::menu::{DeskMenuAt, desk_menu, desk_menu_item};
use super::paint;
use super::search_row::{RowIcon, file_icon_of};
use super::symbolic::symbolic_icon;
use super::table::SIDEWAYS_NOTCH;
use super::tooltip::AnchorRect;
use crate::app_icon::app_icon;
use crate::controls::{SpinnerSize, spinner};
use crate::files::{cached_picture, file_icon_view};
use crate::motion::use_tween_curve;
use crate::prelude::use_overlays;
use crate::style::desktop::{DESK_CAPTION, DESK_TEXT, DESK_TEXT_STRONG};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle, document_paragraph};

/// The heights of the bands (`SearchPreview.qml:215`, `:434`, `:512`, `:522`).
pub const HEADER_HEIGHT: f32 = 52.0;
pub const TOOLBAR_HEIGHT: f32 = 32.0;
pub const FACT_ROW: f32 = 21.0;
/// A row of the table of facts less the 1 px line under it.
const FACT_BODY: f32 = FACT_ROW - 1.0;
const FACTS_HEAD: f32 = 36.0;
const FACTS_MAX_ROWS: f32 = 168.0;

/// One page, or the one picture, of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct PanePage {
    /// What names the picture to the image cache: the file, the page and the width it was rendered at.
    pub key: String,
    /// The page's own size; the pane scales it to `shown_width`.
    pub width: f32,
    pub height: f32,
    /// How wide the page is drawn: the viewport's width at the zoom, or for a picture the width that fits it
    /// (`SearchPreview.qml:97-105`). 0 draws it as wide as the viewport at the zoom.
    pub shown_width: f32,
    /// The rendered picture, an encoded PNG, once the worker has made it.
    pub image: Option<Arc<Vec<u8>>>,
    /// Why there is none.
    pub error: Option<String>,
}

/// What the viewport shows.
#[derive(Clone, Debug, PartialEq)]
pub enum PaneBody {
    /// A spinner: the file is being read.
    Loading,
    /// A message: no preview can be made.
    Message(String),
    /// Pages, one over the other, on a white sheet each when `sheets` (a document), else as they are (a picture).
    Pages { pages: Vec<PanePage>, sheets: bool },
    /// Text, in the monospace face when it is plain.
    Text { text: String, plain: bool },
    /// A table of a database file, with the choice of table and the paging buttons.
    Database(DbView),
    /// The worker's HTML of a document with markup (Markdown, HTML, CSV, mail, an archive's list), in the interface face.
    Rich { html: String },
}

/// A table of a database file, as the pane shows it (`PreviewDatabase.qml`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DbView {
    /// The names of the tables to choose from, and the one shown.
    pub tables: Vec<String>,
    pub table: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// The first row's place in the table, and whether more follow (100 rows make a page).
    pub offset: usize,
    pub has_more: bool,
    /// Another page or table is being read: the rows are dimmed.
    pub loading: bool,
    pub error: String,
}

/// One row of the table of facts.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneFact {
    pub label: String,
    pub value: String,
    /// The value is a path: it is shortened in the middle.
    pub middle: bool,
}

/// How the viewport of the pane is scrolled: what the owner needs to ask for the pages that are in view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaneView {
    /// How far the content is scrolled right and down, in pixels.
    pub x: f32,
    pub y: f32,
    /// The viewport's size.
    pub width: f32,
    pub height: f32,
}

/// What a press on the pane's controls says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneAction {
    /// Another table of a database, by its place in [`DbView::tables`].
    Table(usize),
    /// The previous and the next 100 rows of the table.
    PreviousRows,
    NextRows,
    Background,
    ZoomOut,
    ZoomReset,
    ZoomIn,
    Fit,
    Information,
}

/// The launcher's preview pane. See the module docs.
pub fn search_preview(title: impl Into<String>) -> PreviewPane {
    PreviewPane {
        icon: RowIcon::Symbolic("text-x-generic-symbolic".to_owned()),
        title: title.into(),
        summary: String::new(),
        body: PaneBody::Loading,
        light: false,
        zoom: 1.0,
        label: String::new(),
        facts: Vec::new(),
        information_open: true,
        controls_enabled: false,
        height: 478.0,
        file: String::new(),
        switching: false,
        output: (0.0, 0.0),
        on_action: None,
        on_view: None,
    }
}

/// See [`search_preview`].
#[derive(Clone, PartialEq)]
pub struct PreviewPane {
    icon: RowIcon,
    title: String,
    summary: String,
    body: PaneBody,
    light: bool,
    zoom: f32,
    label: String,
    facts: Vec<PaneFact>,
    information_open: bool,
    controls_enabled: bool,
    height: f32,
    file: String,
    switching: bool,
    output: (f32, f32),
    on_action: Option<EventHandler<PaneAction>>,
    on_view: Option<EventHandler<PaneView>>,
}

impl PreviewPane {
    pub fn icon(mut self, icon: RowIcon) -> Self {
        self.icon = icon;
        self
    }

    /// The file's type and size under its name.
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }

    pub fn body(mut self, body: PaneBody) -> Self {
        self.body = body;
        self
    }

    /// The light background instead of the dark one.
    pub fn light(mut self, light: bool) -> Self {
        self.light = light;
        self
    }

    /// The zoom, 0.5 to 4; the pane shows it as a percentage.
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    /// What the toolbar says about what is in view ("2 / 9", "First 256 KiB", "Preview").
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn facts(mut self, facts: Vec<PaneFact>) -> Self {
        self.facts = facts;
        self
    }

    /// Whether the table of facts is unfolded.
    pub fn information_open(mut self, open: bool) -> Self {
        self.information_open = open;
        self
    }

    /// Whether the zoom buttons work: the file has been read.
    pub fn controls_enabled(mut self, enabled: bool) -> Self {
        self.controls_enabled = enabled;
        self
    }

    /// How tall the pane is: the card's height less its 1 px margin, 478 for the launcher's 480 px card.
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// Which file the pane shows: a new one starts scrolled to its top left.
    pub fn file(mut self, file: impl Into<String>) -> Self {
        self.file = file.into();
        self
    }

    /// The size of the output the pane is on: the table chooser's menu is kept inside it.
    pub fn output(mut self, width: f32, height: f32) -> Self {
        self.output = (width, height);
        self
    }

    /// The file is being swapped for another: the pane fades out over 150 ms, and in again over 200 ms with a slide of 10 px when
    /// this turns false (`SearchPreview.qml:36-60,84-91`).
    pub fn switching(mut self, switching: bool) -> Self {
        self.switching = switching;
        self
    }

    /// Told how the viewport is scrolled and how big it is, each time either changes.
    pub fn on_view(mut self, on_view: impl Into<EventHandler<PaneView>>) -> Self {
        self.on_view = Some(on_view.into());
        self
    }

    pub fn on_action(mut self, on_action: impl Into<EventHandler<PaneAction>>) -> Self {
        self.on_action = Some(on_action.into());
        self
    }
}

/// A 28 px button of the toolbar: a glyph or a short text, a hover and a press layer and a shrink while it is down.
#[derive(PartialEq)]
struct PreviewButton {
    icon: Option<String>,
    text: Option<String>,
    label: String,
    width: f32,
    enabled: bool,
    rotate: f32,
    on_press: EventHandler<()>,
}

impl Component for PreviewButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let on_press = self.on_press.clone();
        let scale = use_tween_curve(
            if self.enabled && pressing() { 0.9 } else { 1.0 },
            DeskMotion::PreviewFade.duration(&tokens),
            DeskMotion::PreviewFade.curve(),
        );
        let state = super::control::ControlState {
            hovered: self.enabled && hovering(),
            pressed: self.enabled && pressing(),
            selected: false,
            enabled: self.enabled,
            focused: false,
        };
        let ink = if self.enabled {
            DeskPaint::Muted
        } else {
            DeskPaint::Hover
        };
        let content: Element = match (&self.icon, &self.text) {
            (Some(icon), _) => rect()
                .rotate(self.rotate)
                .opacity(if self.enabled { 1.0 } else { 0.4 })
                .child(
                    symbolic_icon(icon.clone())
                        .size(IconSize::Control)
                        .paint(paint(DeskPaint::Muted)),
                )
                .into_element(),
            (None, Some(text)) => TextStyle {
                size: TextSize::Xs,
                ..DESK_CAPTION
            }
            .in_ink(Ink::Desk(if self.enabled { DeskPaint::Muted } else { ink }))
            .label(&tokens, text.clone())
            .max_lines(1)
            .into_element(),
            (None, None) => rect().into_element(),
        };
        rect()
            .component("PreviewButton")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .a11y_focusable(self.enabled)
            .width(Size::px(self.width))
            .tw(&tokens, &[h(Dim::Box7)])
            .scale(scale)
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
                    })
                    .on_global_pointer_up(move |_| pressing.set_if_modified(false))
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        on_press.call(());
                    })
            })
            .child(super::control::control_surface(
                &tokens,
                Paint::Transparent,
                state,
                Radius::Inner,
            ))
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(self.width))
                    .tw(&tokens, &[h(Dim::Box7), center()])
                    .child(content),
            )
    }
}

/// The noise tile of `SearchPreview.qml:262,273`: 128 px square, repeated over the viewport.
const NOISE_TILE: f32 = 128.0;
const DARK_NOISE: &[u8] = include_bytes!("../../assets/preview/imagedoc-darknoise.png");
const LIGHT_NOISE: &[u8] = include_bytes!("../../assets/preview/imagedoc-lightnoise.png");

/// A layer of `image` tiles over a `width` x `height` viewport, `opacity` opaque, clipped by the viewport that holds it.
fn noise_layer(
    key: &'static str,
    image: &'static [u8],
    width: f32,
    height: f32,
    opacity: f32,
) -> Element {
    let columns = (width / NOISE_TILE).ceil().max(1.0) as usize;
    let rows = (height / NOISE_TILE).ceil().max(1.0) as usize;
    rect()
        .position(Position::new_absolute().top(0.0).left(0.0))
        .width(Size::px(columns as f32 * NOISE_TILE))
        .height(Size::px(rows as f32 * NOISE_TILE))
        .opacity(opacity)
        .interactive(false)
        .child(
            rect()
                .tw_layout(&[w_full(), h_full(), flex_col()])
                .children((0..rows).map(|row| {
                    rect()
                        .key(row)
                        .tw_layout(&[w_full(), flex_row()])
                        .height(Size::px(NOISE_TILE))
                        .children((0..columns).map(|column| {
                            ImageViewer::new((key.to_owned(), bytes::Bytes::from_static(image)))
                                .key(column)
                                .width(Size::px(NOISE_TILE))
                                .height(Size::px(NOISE_TILE))
                                .into_element()
                        }))
                        .into_element()
                })),
        )
        .into_element()
}

fn rule(tokens: &crate::theme::Tokens) -> Rect {
    rect().tw(
        tokens,
        &[w_full(), h(Dim::Hairline), bg(paint(DeskPaint::Outline))],
    )
}

/// The grid of a database table: a heading row and the rows, each cell 140 px wide at least, scrolled both ways.
fn grid(view: &DbView, zoom: f32, viewport_width: f32, tokens: &crate::theme::Tokens) -> Element {
    let columns = view.columns.len().max(1) as f32;
    let column = (viewport_width / columns).max(140.0) * zoom;
    let height = 27.0 * zoom;
    let line = |cells: &[String], heading: bool| -> Element {
        rect()
            .height(Size::px(height))
            .tw(tokens, &[flex_row()])
            .children(cells.iter().map(|cell| {
                rect()
                    .width(Size::px(column))
                    .height(Size::px(height))
                    .tw(
                        tokens,
                        &[
                            border(Line::Edge(paint(DeskPaint::Outline))),
                            p(Space::new(5.0, 5.0)),
                            bg(if heading {
                                paint(DeskPaint::Elevated)
                            } else {
                                Paint::Transparent
                            }),
                        ],
                    )
                    .child(
                        TextStyle {
                            size: TextSize::Xs,
                            ..DESK_CAPTION
                        }
                        .in_ink(Ink::Desk(DeskPaint::Text))
                        .label(tokens, cell.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                    )
                    .into_element()
            }))
            .into_element()
    };
    ScrollView::new()
        .expanded()
        .horizontal_wheel_step(SIDEWAYS_NOTCH)
        .child(
            rect()
                .width(Size::px(column * columns))
                .opacity(if view.loading { 0.35 } else { 1.0 })
                .child(line(&view.columns, true))
                .children(view.rows.iter().map(|row| line(row, false))),
        )
        .into_element()
}

/// The picture of a page, scaled to `width`.
fn page_view(page: &PanePage, width: f32, sheet: bool, tokens: &crate::theme::Tokens) -> Element {
    let height = if page.width > 0.0 {
        width * page.height / page.width
    } else {
        width
    };
    let message_room = width.min(Dim::PreviewMessage.px());
    let mut frame = rect().width(Size::px(width)).height(Size::px(height));
    match (&page.image, &page.error) {
        (Some(bytes), _) => {
            let image = ImageViewer::new((page.key.clone(), bytes::Bytes::copy_from_slice(bytes)))
                .width(Size::px(width))
                .height(Size::px(height));
            if sheet {
                frame = frame.tw(tokens, &[bg(paint(DeskPaint::PreviewSheet))]);
            }
            frame.child(image).into_element()
        }
        (None, Some(error)) => frame
            .tw(tokens, &[center()])
            .child(
                DESK_CAPTION
                    .in_ink(Ink::Desk(DeskPaint::Muted))
                    .paragraph(tokens, error.clone())
                    .max_lines(6)
                    .width(Size::px(message_room)),
            )
            .into_element(),
        (None, None) => frame
            .tw(tokens, &[center()])
            .child(spinner(SpinnerSize::Medium).ink(Paint::Desk(DeskPaint::Muted)))
            .into_element(),
    }
}

impl Component for PreviewPane {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let overlays = use_overlays();
        let combo = use_state(Area::default);
        let scroll = use_scroll_controller(ScrollConfig::default);
        let mut port = use_state(|| (0.0_f32, 0.0_f32));
        let viewport = port();
        let (scrolled_x, scrolled_y): (i32, i32) = scroll.into();
        // A new file starts at the top left.
        {
            let mut reset = scroll;
            use_side_effect_with_deps(&self.file, move |_| {
                reset.scroll_to_x(0);
                reset.scroll_to_y(0);
            });
        }
        // The owner is told how the viewport is scrolled and how big it is. A side effect keeps the callback of its first
        // render, so everything it acts on comes in through the dependencies.
        {
            let report = self.on_view.clone();
            let deps = (
                scrolled_x,
                scrolled_y,
                viewport.0.to_bits(),
                viewport.1.to_bits(),
            );
            use_side_effect_with_deps(
                &deps,
                move |&(x, y, width, height): &(i32, i32, u32, u32)| {
                    if let Some(report) = &report {
                        report.call(PaneView {
                            x: -x as f32,
                            y: -y as f32,
                            width: f32::from_bits(width),
                            height: f32::from_bits(height),
                        });
                    }
                },
            );
        }
        // A zoom keeps the middle of the view where it was (`zoomFocusX`, `onZoomChanged`).
        {
            let mut last = use_state(|| self.zoom);
            let mut recentre = scroll;
            let deps = (
                self.zoom.to_bits(),
                scrolled_x,
                scrolled_y,
                viewport.0.to_bits(),
                viewport.1.to_bits(),
            );
            use_side_effect_with_deps(
                &deps,
                move |&(zoom, x, y, width, height): &(u32, i32, i32, u32, u32)| {
                    let (zoom, width, height) = (
                        f32::from_bits(zoom),
                        f32::from_bits(width),
                        f32::from_bits(height),
                    );
                    // Peeked, not read: a read would subscribe this effect to `last`, and the write below would run it again, for
                    // ever.
                    let before = *last.peek();
                    if (before - zoom).abs() < f32::EPSILON || before <= 0.0 {
                        last.set_if_modified(zoom);
                        return;
                    }
                    last.set_if_modified(zoom);
                    let ratio = zoom / before;
                    let centre_x = -(x as f32) + width / 2.0;
                    let centre_y = -(y as f32) + height / 2.0;
                    recentre.scroll_to_x(-((centre_x * ratio - width / 2.0).max(0.0) as i32));
                    recentre.scroll_to_y(-((centre_y * ratio - height / 2.0).max(0.0) as i32));
                },
            );
        }

        // The file being swapped fades out over 150 ms and comes back over 200 ms (`Theme.previewCloseMotion`, `previewMotion`).
        let swap = use_tween_curve(
            if self.switching { 0.0 } else { 1.0 },
            if self.switching { 150 } else { 200 },
            DeskMotion::PreviewFade.curve(),
        );
        let slide = if self.switching {
            0.0
        } else {
            (1.0 - swap) * 10.0
        };
        let act = |action: PaneAction| {
            let handler = self.on_action.clone();
            EventHandler::from(move |()| {
                if let Some(handler) = &handler {
                    handler.call(action);
                }
            })
        };
        // The facts unfold and fold over 180 ms, and appear over 260 ms when the first arrive.
        let reveal = use_tween_curve(
            if self.facts.is_empty() { 0.0 } else { 1.0 },
            260,
            DeskMotion::PreviewFade.curve(),
        );
        let expansion = use_tween_curve(
            if self.information_open { 1.0 } else { 0.0 },
            DeskMotion::PreviewFade.duration(&tokens),
            DeskMotion::PreviewFade.curve(),
        );
        let background = if self.light {
            DeskPaint::PreviewLight.color(&tokens)
        } else {
            DeskPaint::PreviewDark.color(&tokens)
        };
        let ink = if self.light {
            DeskPaint::PreviewDark.color(&tokens)
        } else {
            DeskPaint::Text.color(&tokens)
        };

        // The header: the file's icon (24 x 28), its name and a line about it.
        let header_icon: Element = match &self.icon {
            RowIcon::File {
                path,
                folder,
                picture,
            } => {
                let icon = file_icon_view(&tokens, &file_icon_of(path, *folder), 28_u16, false);
                match picture {
                    Some(png) => cached_picture(&tokens, png.clone(), 28, icon),
                    None => icon,
                }
            }
            RowIcon::App(name) => app_icon(name.clone(), IconSize::App)
                .edge(28.0)
                .into_element(),
            RowIcon::Symbolic(name) => symbolic_icon(name.clone()).edge(24.0).into_element(),
            RowIcon::Mark(_) => rect().into_element(),
        };
        let header = rect()
            .width(Size::fill())
            .height(Size::px(HEADER_HEIGHT))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(Space::new(10.0, 10.0)),
                ],
            )
            .child(rect().tw(&tokens, &[w(Dim::Box1)]))
            .child(
                rect()
                    .tw(&tokens, &[w(Dim::Box6), h(Dim::Box7)])
                    .child(header_icon),
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .tw(&tokens, &[flex_col(), gap(S0_5)])
                    .child(
                        DESK_TEXT_STRONG
                            .label(&tokens, self.title.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .child(
                        TextStyle {
                            size: TextSize::Xs,
                            ..DESK_CAPTION
                        }
                        .label(
                            &tokens,
                            if self.summary.is_empty() {
                                crate::tr!("ui-search-preview-summary-default")
                            } else {
                                self.summary.clone()
                            },
                        )
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                    ),
            )
            .child(rect().width(Size::px(0.0)));

        // The viewport.
        let viewport_width = 498.0 - 16.0;
        let content: Element = match &self.body {
            PaneBody::Loading => rect()
                .expanded()
                .tw(&tokens, &[center()])
                .child(spinner(SpinnerSize::Medium).ink(Paint::Desk(DeskPaint::Muted)))
                .into_element(),
            PaneBody::Message(message) => rect()
                .expanded()
                .tw(&tokens, &[center(), p(Space::new(24.0, 24.0))])
                .child(
                    DESK_TEXT
                        .in_ink(Ink::Desk(DeskPaint::Muted))
                        .paragraph(&tokens, message.clone())
                        .text_align(TextAlign::Center),
                )
                .into_element(),
            PaneBody::Pages { pages, sheets } => {
                let fallback = viewport_width * self.zoom;
                let width_of = |page: &PanePage| {
                    if page.shown_width > 0.0 {
                        page.shown_width
                    } else {
                        fallback
                    }
                };
                // A page wider than the viewport makes the content wider: the pane pans sideways (`contentWidth` of the list).
                let widest = pages.iter().map(width_of).fold(0.0_f32, f32::max);
                let content_width = (widest + 16.0).max(viewport.0.max(viewport_width + 16.0));
                ScrollView::new_controlled(scroll)
                    .expanded()
                    .horizontal_wheel_step(SIDEWAYS_NOTCH)
                    .on_sized(move |event: Event<SizedEventData>| {
                        port.set_if_modified((event.area.width(), event.area.height()));
                    })
                    .child(
                        rect()
                            .width(Size::px(content_width))
                            .tw(
                                &tokens,
                                &[
                                    flex_col(),
                                    items(Align::Center),
                                    gap(Space::new(12.0, 12.0)),
                                    p(Space::new(8.0, 8.0)),
                                ],
                            )
                            .children(
                                pages
                                    .iter()
                                    .map(|page| page_view(page, width_of(page), *sheets, &tokens)),
                            ),
                    )
                    .into_element()
            }
            PaneBody::Database(view) => {
                let act_table = |index: usize| {
                    let handler = self.on_action.clone();
                    EventHandler::from(move |()| {
                        if let Some(handler) = &handler {
                            handler.call(PaneAction::Table(index));
                        }
                    })
                };
                let output = self.output;
                let tables = view.tables.clone();
                let selected = view.table.clone();
                let choices: Vec<EventHandler<()>> = (0..tables.len()).map(act_table).collect();
                let combo_area = combo;
                let open_menu = move |()| {
                    let items = tables
                        .iter()
                        .zip(choices.iter())
                        .map(|(name, choose)| {
                            let choose = choose.clone();
                            desk_menu_item(name.clone(), move |()| choose.call(()))
                                .checked(*name == selected)
                        })
                        .collect();
                    overlays.show_desk_menu(
                        DeskMenuAt::Below(AnchorRect::of(&combo_area.read())),
                        desk_menu(items)
                            .output(output.0, output.1)
                            .name(crate::tr!("ui-search-preview-table")),
                    );
                };
                let mut combo_state = combo;
                let status = if view.rows.is_empty() {
                    crate::tr!("ui-search-preview-no-rows")
                } else {
                    crate::tr!(
                        "ui-search-preview-rows",
                        first = (view.offset + 1) as i64,
                        last = (view.offset + view.rows.len()) as i64
                    )
                };
                let message = if !view.error.is_empty() {
                    Some(view.error.clone())
                } else if view.tables.is_empty() {
                    Some(crate::tr!("ui-search-preview-no-tables"))
                } else {
                    None
                };
                let mut body = rect()
                    .expanded()
                    .tw(
                        &tokens,
                        &[
                            flex_col(),
                            grow_children(),
                            p(Space::new(8.0, 8.0)),
                            gap(Space::new(6.0, 6.0)),
                        ],
                    )
                    .child(
                        rect()
                            .component("DatabaseTable")
                            .a11y_role(AccessibilityRole::Button)
                            .a11y_alt(crate::tr!("ui-search-preview-table"))
                            .tw(&tokens, &[w_full(), h(Dim::Box7_5)])
                            .on_sized(move |event: Event<SizedEventData>| {
                                combo_state.set(event.area)
                            })
                            .on_press(move |event: Event<PressEventData>| {
                                event.stop_propagation();
                                open_menu(());
                            })
                            .tw(
                                &tokens,
                                &[
                                    flex_row(),
                                    grow_children(),
                                    items(Align::Center),
                                    rounded(Radius::Inner),
                                    bg(paint(DeskPaint::Elevated)),
                                    border(Line::Edge(paint(DeskPaint::Outline))),
                                    px(Space::new(8.0, 8.0)),
                                ],
                            )
                            .child(
                                rect().width(Size::flex(1.0)).child(
                                    TextStyle {
                                        size: TextSize::Xs,
                                        ..DESK_CAPTION
                                    }
                                    .in_ink(Ink::Desk(DeskPaint::Text))
                                    .label(&tokens, view.table.clone())
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis),
                                ),
                            )
                            .child(
                                symbolic_icon("pan-down-symbolic")
                                    .size(IconSize::Control)
                                    .paint(paint(DeskPaint::Muted)),
                            ),
                    );
                body = body.child(
                    rect()
                        .width(Size::fill())
                        .height(Size::flex(1.0))
                        .tw(&tokens, &[clip()])
                        .child(match message {
                            Some(text) => rect()
                                .expanded()
                                .tw(&tokens, &[center()])
                                .child(
                                    DESK_TEXT
                                        .in_ink(Ink::Desk(DeskPaint::Muted))
                                        .label(&tokens, text),
                                )
                                .into_element(),
                            None => grid(view, self.zoom, viewport_width, &tokens),
                        })
                        .maybe_child(view.loading.then(|| {
                            rect()
                                .position(Position::new_absolute().top(0.0).left(0.0))
                                .expanded()
                                .tw(&tokens, &[center()])
                                .child(
                                    spinner(SpinnerSize::Medium).ink(Paint::Desk(DeskPaint::Muted)),
                                )
                        })),
                );
                body.child(
                    rect()
                        .tw(&tokens, &[w_full(), h(Dim::Box7)])
                        .tw(
                            &tokens,
                            &[flex_row(), grow_children(), items(Align::Center)],
                        )
                        .child(
                            rect().width(Size::flex(1.0)).child(
                                TextStyle {
                                    size: TextSize::Xs,
                                    ..DESK_CAPTION
                                }
                                .label(&tokens, status)
                                .max_lines(1),
                            ),
                        )
                        .child(
                            super::control::desk_button(
                                crate::tr!("ui-search-preview-previous-rows"),
                                act(PaneAction::PreviousRows),
                            )
                            .flat()
                            .height(Dim::Box7)
                            .enabled(!view.loading && view.offset > 0),
                        )
                        .child(
                            super::control::desk_button(
                                crate::tr!("ui-search-preview-next-rows"),
                                act(PaneAction::NextRows),
                            )
                            .flat()
                            .height(Dim::Box7)
                            .enabled(!view.loading && view.has_more),
                        ),
                )
                .into_element()
            }
            PaneBody::Rich { html } => {
                let link = DeskPaint::Accent.color(&tokens);
                let rule = DeskPaint::Muted.color(&tokens).with_a(96);
                ScrollView::new()
                    .expanded()
                    .child(
                        rect()
                            .width(Size::fill())
                            .tw(&tokens, &[p(Space::new(16.0, 16.0))])
                            .child(super::rich_text::rich_text(
                                &tokens,
                                html,
                                13.0 * self.zoom,
                                ink,
                                link,
                                rule,
                            )),
                    )
                    .into_element()
            }
            PaneBody::Text { text, plain } => {
                let mut paragraph = document_paragraph(13.0 * self.zoom, ink)
                    .width(Size::fill())
                    .span(text.clone());
                if *plain {
                    paragraph = paragraph.font_family(crate::typography::mono_family());
                }
                ScrollView::new()
                    .expanded()
                    .child(
                        rect()
                            .width(Size::fill())
                            .tw(&tokens, &[p(Space::new(16.0, 16.0))])
                            .child(paragraph),
                    )
                    .into_element()
            }
        };
        let dark_noise = use_tween_curve(
            if self.light { 0.0 } else { 1.0 },
            DeskMotion::PreviewFade.duration(&tokens),
            DeskMotion::PreviewFade.curve(),
        );
        let viewport_height = self.height;
        let viewport = rect()
            .width(Size::fill())
            .height(Size::flex(1.0))
            .tw(&tokens, &[clip(), fill(background)])
            .child(noise_layer(
                "preview-dark-noise",
                DARK_NOISE,
                viewport_width + 16.0,
                viewport_height,
                dark_noise,
            ))
            .child(noise_layer(
                "preview-light-noise",
                LIGHT_NOISE,
                viewport_width + 16.0,
                viewport_height,
                1.0 - dark_noise,
            ))
            .child(content);

        // The toolbar.
        let enabled = self.controls_enabled;
        let button = |icon: Option<&str>,
                      text: Option<String>,
                      label: &str,
                      width: f32,
                      action: PaneAction,
                      can: bool,
                      rotate: f32| {
            PreviewButton {
                icon: icon.map(str::to_owned),
                text,
                label: label.to_owned(),
                width,
                enabled: can,
                rotate,
                on_press: act(action),
            }
            .into_element()
        };
        let toolbar = rect()
            .width(Size::fill())
            .height(Size::px(TOOLBAR_HEIGHT))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(Space::new(4.0, 4.0)),
                ],
            )
            .child(rect().tw(&tokens, &[w(Dim::Box3_5)]))
            .child(
                rect().width(Size::flex(1.0)).child(
                    TextStyle {
                        size: TextSize::Xs,
                        ..DESK_CAPTION
                    }
                    .label(&tokens, self.label.clone())
                    .max_lines(1),
                ),
            )
            .child(button(
                Some(if self.light {
                    "weather-clear-night-symbolic"
                } else {
                    "weather-clear-symbolic"
                }),
                None,
                &if self.light {
                    crate::tr!("ui-search-preview-background-dark")
                } else {
                    crate::tr!("ui-search-preview-background-light")
                },
                28.0,
                PaneAction::Background,
                true,
                0.0,
            ))
            .child(button(
                Some("zoom-out-symbolic"),
                None,
                &crate::tr!("ui-search-preview-zoom-out"),
                28.0,
                PaneAction::ZoomOut,
                enabled && self.zoom > 0.5,
                0.0,
            ))
            .child(button(
                None,
                Some(crate::tr!(
                    "ui-search-preview-zoom-level",
                    percent = (self.zoom * 100.0).round() as i64
                )),
                &crate::tr!("ui-search-preview-zoom-reset"),
                48.0,
                PaneAction::ZoomReset,
                enabled,
                0.0,
            ))
            .child(button(
                Some("zoom-in-symbolic"),
                None,
                &crate::tr!("ui-search-preview-zoom-in"),
                28.0,
                PaneAction::ZoomIn,
                enabled && self.zoom < 4.0,
                0.0,
            ))
            .child(button(
                Some("zoom-fit-best-symbolic"),
                None,
                &crate::tr!("ui-search-preview-zoom-fit"),
                28.0,
                PaneAction::Fit,
                enabled,
                0.0,
            ))
            .child(rect().tw(&tokens, &[w(Dim::Box2)]));

        // The facts.
        let rows = self.facts.len() as f32;
        let body = (rows * FACT_ROW).min(FACTS_MAX_ROWS);
        let height = (FACTS_HEAD + body * expansion) * reveal;
        let facts = rect()
            .width(Size::fill())
            .height(Size::px(height))
            .opacity(reveal)
            .tw(&tokens, &[clip(), px(Space::new(14.0, 14.0))])
            .child(
                rect()
                    .width(Size::fill())
                    .tw(&tokens, &[flex_col()])
                    .child(
                        rect()
                            .tw(
                                &tokens,
                                &[
                                    w_full(),
                                    h(Dim::Box6),
                                    flex_row(),
                                    grow_children(),
                                    items(Align::Center),
                                ],
                            )
                            .child(
                                rect().width(Size::flex(1.0)).child(
                                    DESK_CAPTION
                                        .semibold()
                                        .in_ink(Ink::Desk(DeskPaint::Text))
                                        .label(&tokens, crate::tr!("ui-search-preview-information"))
                                        .max_lines(1),
                                ),
                            )
                            .child(button(
                                Some("pan-down-symbolic"),
                                None,
                                &if self.information_open {
                                    crate::tr!("ui-search-preview-information-hide")
                                } else {
                                    crate::tr!("ui-search-preview-information-show")
                                },
                                28.0,
                                PaneAction::Information,
                                true,
                                180.0 * expansion,
                            )),
                    )
                    .child(
                        ScrollView::new()
                            .width(Size::fill())
                            .height(Size::px(body * expansion))
                            .child(rect().width(Size::fill()).children(
                                self.facts.iter().enumerate().map(|(index, fact)| {
                                    fact_row(fact, index + 1 < self.facts.len(), &tokens)
                                }),
                            )),
                    ),
            );

        rect()
            .component("SearchPreview")
            .width(Size::fill())
            .height(Size::px(self.height))
            .opacity(swap)
            .offset_x(slide)
            .tw(&tokens, &[flex_col(), grow_children()])
            .child(header)
            .child(rule(&tokens))
            .child(viewport)
            .child(rule(&tokens))
            .child(toolbar)
            .child(facts)
    }
}

/// One row of the table: the label in a 98 px column, the value to its right, a line under all but the last.
fn fact_row(fact: &PaneFact, line: bool, tokens: &crate::theme::Tokens) -> Element {
    let small = TextStyle {
        size: TextSize::Xs,
        ..DESK_CAPTION
    };
    rect()
        .width(Size::fill())
        .height(Size::px(FACT_ROW))
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(FACT_BODY))
                .tw(
                    tokens,
                    &[
                        flex_row(),
                        grow_children(),
                        items(Align::Center),
                        gap(Space::new(10.0, 10.0)),
                    ],
                )
                .child(
                    rect().tw(tokens, &[w(Dim::FactLabel)]).child(
                        small
                            .label(tokens, fact.label.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
                )
                .child(
                    rect()
                        .width(Size::flex(1.0))
                        .tw(tokens, &[flex_row(), justify(Align::End)])
                        .child(
                            small
                                .medium()
                                .in_ink(Ink::Desk(DeskPaint::Text))
                                .label(tokens, fact.value.clone())
                                .max_lines(1)
                                .text_overflow(if fact.middle {
                                    TextOverflow::Ellipsis
                                } else {
                                    TextOverflow::Ellipsis
                                }),
                        ),
                ),
        )
        .maybe(line, |row| {
            row.child(
                rect()
                    .position(Position::new_absolute().bottom(0.0).left(0.0))
                    .tw(
                        tokens,
                        &[
                            w_full(),
                            h(Dim::Hairline),
                            bg(paint(DeskPaint::SearchRowSeparator)),
                        ],
                    ),
            )
        })
        .into_element()
}
