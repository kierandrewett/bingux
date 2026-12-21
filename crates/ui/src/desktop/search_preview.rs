//! The file preview of the launcher: `SearchPreview.qml`.
//!
//! A 480 px card of five bands: a 52 px header (the file's icon, its name, its type and size), a viewport that shows the
//! file (a spinner while it loads, a message when it cannot be shown, its pages, or its text), a 32 px toolbar (what is in view,
//! the background switch and the zoom buttons) and a table of facts that folds away. The pane draws what it is given and
//! reports presses; the owner asks the preview worker for the file, keeps the zoom and chooses which pages to rasterise.
//!
//! The background is `#222222` in the dark and `#f4f4f4` in the light, as `SearchPreview.qml:256` has it. The noise texture the
//! QML tiles over it is not drawn.

use std::sync::Arc;

use freya::prelude::*;

use crate::component::ComponentName;

use super::paint;
use super::search_row::{RowIcon, file_icon_of};
use super::symbolic::symbolic_icon;
use crate::app_icon::app_icon;
use crate::controls::{SpinnerSize, spinner};
use crate::files::file_icon_view;
use crate::motion::use_tween_curve;
use crate::style::desktop::{DESK_CAPTION, DESK_TEXT, DESK_TEXT_STRONG};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// The heights of the bands (`SearchPreview.qml:215`, `:434`, `:512`, `:522`).
pub const HEADER_HEIGHT: f32 = 52.0;
pub const TOOLBAR_HEIGHT: f32 = 32.0;
pub const FACT_ROW: f32 = 21.0;
const FACTS_HEAD: f32 = 36.0;
const FACTS_MAX_ROWS: f32 = 168.0;

/// One page, or the one picture, of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct PanePage {
    /// What names the picture to the image cache: the file, the page and the width it was rendered at.
    pub key: String,
    /// The page's own size; the pane scales it to the viewport.
    pub width: f32,
    pub height: f32,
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
}

/// One row of the table of facts.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneFact {
    pub label: String,
    pub value: String,
    /// The value is a path: it is shortened in the middle.
    pub middle: bool,
}

/// What a press on the pane's controls says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneAction {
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
        on_action: None,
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
    on_action: Option<EventHandler<PaneAction>>,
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
            .height(Size::px(28.0))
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
                    .height(Size::px(28.0))
                    .tw(&tokens, &[center()])
                    .child(content),
            )
    }
}

fn rule(tokens: &crate::theme::Tokens) -> Rect {
    rect()
        .width(Size::fill())
        .height(Size::px(1.0))
        .tw(tokens, &[bg(paint(DeskPaint::Outline))])
}

/// The picture of a page, scaled to `width`.
fn page_view(page: &PanePage, width: f32, sheet: bool, tokens: &crate::theme::Tokens) -> Element {
    let height = if page.width > 0.0 {
        width * page.height / page.width
    } else {
        width
    };
    let mut frame = rect().width(Size::px(width)).height(Size::px(height));
    match (&page.image, &page.error) {
        (Some(bytes), _) => {
            let image = ImageViewer::new((page.key.clone(), bytes::Bytes::copy_from_slice(bytes)))
                .width(Size::px(width))
                .height(Size::px(height));
            if sheet {
                frame = frame.tw(tokens, &[fill(Color::WHITE)]);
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
                    .width(Size::px(width.min(280.0) - 0.0)),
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
            Color::from_rgb(0xf4, 0xf4, 0xf4)
        } else {
            Color::from_rgb(0x22, 0x22, 0x22)
        };
        let ink = if self.light {
            Color::from_rgb(0x22, 0x22, 0x22)
        } else {
            DeskPaint::Text.color(&tokens)
        };

        // The header: the file's icon (24 x 28), its name and a line about it.
        let header_icon: Element = match &self.icon {
            RowIcon::File { path, folder } => {
                let icon = file_icon_of(path, *folder);
                file_icon_view(&tokens, &icon, 28_u16, false)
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
                    items(Align::Center),
                    gap(Space::new(10.0, 10.0)),
                ],
            )
            .child(rect().width(Size::px(4.0)))
            .child(
                rect()
                    .width(Size::px(24.0))
                    .height(Size::px(28.0))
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
                                "Preview".to_owned()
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
                let width = viewport_width * self.zoom;
                ScrollView::new()
                    .expanded()
                    .child(
                        rect()
                            .width(Size::fill())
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
                                    .map(|page| page_view(page, width, *sheets, &tokens)),
                            ),
                    )
                    .into_element()
            }
            PaneBody::Text { text, plain } => {
                let mut paragraph = paragraph()
                    .color(ink)
                    .font_size(13.0 * self.zoom)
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
        let viewport = rect()
            .width(Size::fill())
            .height(Size::flex(1.0))
            .tw(&tokens, &[clip(), fill(background)])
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
                &[flex_row(), items(Align::Center), gap(Space::new(4.0, 4.0))],
            )
            .child(rect().width(Size::px(14.0)))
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
                if self.light {
                    "Use dark background"
                } else {
                    "Use light background"
                },
                28.0,
                PaneAction::Background,
                true,
                0.0,
            ))
            .child(button(
                Some("zoom-out-symbolic"),
                None,
                "Zoom out",
                28.0,
                PaneAction::ZoomOut,
                enabled && self.zoom > 0.5,
                0.0,
            ))
            .child(button(
                None,
                Some(format!("{}%", (self.zoom * 100.0).round())),
                "Reset zoom to 100% (Ctrl+0)",
                48.0,
                PaneAction::ZoomReset,
                enabled,
                0.0,
            ))
            .child(button(
                Some("zoom-in-symbolic"),
                None,
                "Zoom in",
                28.0,
                PaneAction::ZoomIn,
                enabled && self.zoom < 4.0,
                0.0,
            ))
            .child(button(
                Some("zoom-fit-best-symbolic"),
                None,
                "Reset zoom (Ctrl+0)",
                28.0,
                PaneAction::Fit,
                enabled,
                0.0,
            ))
            .child(rect().width(Size::px(8.0)));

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
                            .width(Size::fill())
                            .height(Size::px(24.0))
                            .tw(&tokens, &[flex_row(), items(Align::Center)])
                            .child(
                                rect().width(Size::flex(1.0)).child(
                                    TextStyle {
                                        weight: FontWeight::SEMI_BOLD,
                                        ..DESK_CAPTION
                                    }
                                    .in_ink(Ink::Desk(DeskPaint::Text))
                                    .label(&tokens, "Information")
                                    .max_lines(1),
                                ),
                            )
                            .child(button(
                                Some("pan-down-symbolic"),
                                None,
                                if self.information_open {
                                    "Hide information"
                                } else {
                                    "Show information"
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
            .tw(&tokens, &[flex_col()])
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
                .height(Size::px(FACT_ROW - 1.0))
                .tw(
                    tokens,
                    &[
                        flex_row(),
                        items(Align::Center),
                        gap(Space::new(10.0, 10.0)),
                    ],
                )
                .child(
                    rect().width(Size::px(98.0)).child(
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
                            TextStyle {
                                weight: FontWeight::MEDIUM,
                                ..small
                            }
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
                    .width(Size::fill())
                    .height(Size::px(1.0))
                    .tw(tokens, &[bg(paint(DeskPaint::SearchRowSeparator))]),
            )
        })
        .into_element()
}
