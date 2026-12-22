//! A result row of the launcher: `SearchResult.qml`.
//!
//! A row is presentation only. The owner of the list says which row is selected, which rows are dimmed (a query is
//! waiting for its results), where the text matched and whether a preview is on offer, and does the hit testing and the
//! scrolling itself (the QML list is a plain column of rows of known heights, so an owner can).
//!
//! Four shapes, by the height they take:
//!
//! | Kind | Height | Contents |
//! | --- | --- | --- |
//! | [`RowKind::Standard`] | 50 | a 34 px icon, a title and a subtitle that scroll when selected, the selection chevron |
//! | [`RowKind::Web`] | 38 | a 20 px icon, the title, the search engine's name at the right |
//! | [`RowKind::Calculation`] | 78 | a 50 px symbolic icon, the answer in 23 px accent type, the question under it |
//! | [`RowKind::Weather`] | 84 | a 46 px symbolic icon, a small title, two wrapped lines, the source's name |
//!
//! The selected row is filled with the selection colour inside a 1 px outline; no row has a hover look. A selected row
//! shows a chevron that slides in over 230 ms (once for each time the owner says it is an `entrance`), and a row that
//! can be previewed shows "Preview" or "Hide" beside it, which the chevron and label move for when the preview opens.

use freya::prelude::*;

use crate::component::ComponentName;

use super::marquee::{MarqueeRun, marquee_text};
use super::paint;
use super::symbolic::symbolic_icon;
use crate::app_icon::app_icon;
use crate::controls::text_width;
use crate::files::{FileIcon, FileKind, cached_picture, file_icon_view};
use crate::motion::{use_tween_curve, use_tween_with};
use crate::style::desktop::{DESK_CAPTION, DESK_TEXT, DESK_TEXT_MEDIUM, space};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// The inset of the launcher's card (6 px) and of its preview card (1 px).
pub const CARD_INSET: Space = Space::new(6.0, 6.0);
pub const EDGE_INSET: Space = Space::new(1.0, 1.0);

/// How tall each kind of row is (`SearchResult.qml:50`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// An application, a file, a folder, a command: [`Dim::SearchResult`], 50 px.
    Standard,
    /// A web search: 38 px.
    Web,
    /// A calculation or a unit conversion: 78 px.
    Calculation,
    /// The weather: 84 px.
    Weather,
}

impl RowKind {
    /// The height of the row in logical pixels.
    pub fn height(self) -> f32 {
        match self {
            RowKind::Standard => Dim::SearchResult.px(),
            RowKind::Web => 38.0,
            RowKind::Calculation => 78.0,
            RowKind::Weather => 84.0,
        }
    }
}

/// What a row's icon is.
#[derive(Clone, Debug, PartialEq)]
pub enum RowIcon {
    /// A symbolic glyph of the desktop's set, tinted muted.
    Symbolic(String),
    /// An application's full-colour icon, by the name of the icon theme.
    App(String),
    /// A file or a folder: the icon the Files app shows for it, or, when `picture` is set, the thumbnail the desktop's cache holds
    /// (a PNG), with the icon showing until it is read.
    File {
        path: String,
        folder: bool,
        picture: Option<std::path::PathBuf>,
    },
    /// A full-colour mark of an SVG that belongs to the owner (the web search engine's).
    Mark(&'static [u8]),
}

/// The "Preview" label of a selected row whose file can be previewed, and whether the preview is open.
#[derive(Clone, Debug, PartialEq)]
pub struct RowPreview {
    pub label: String,
    pub open: bool,
}

/// The right margin of a row's text when a preview is on offer on the selected row (`SearchResult.qml:314`), and the width
/// at the right of the row that a click toggles the preview in (`:561`).
pub const PREVIEW_RESERVE: f32 = 96.0;

/// A row of the launcher's result list. See the module docs.
pub fn search_row(kind: RowKind) -> SearchRow {
    SearchRow {
        kind,
        icon: RowIcon::Symbolic("system-search-symbolic".to_owned()),
        title: Vec::new(),
        subtitle: Vec::new(),
        rest_subtitle: None,
        subtitle_offset: None,
        provider: String::new(),
        engine: String::new(),
        selected: false,
        enabled: true,
        preview: None,
        entrance: false,
        name: String::new(),
    }
}

/// See [`search_row`].
#[derive(Clone, PartialEq)]
pub struct SearchRow {
    kind: RowKind,
    icon: RowIcon,
    title: Vec<MarqueeRun>,
    subtitle: Vec<MarqueeRun>,
    rest_subtitle: Option<Vec<MarqueeRun>>,
    subtitle_offset: Option<f32>,
    provider: String,
    engine: String,
    selected: bool,
    enabled: bool,
    preview: Option<RowPreview>,
    entrance: bool,
    name: String,
}

impl SearchRow {
    pub fn icon(mut self, icon: RowIcon) -> Self {
        self.icon = icon;
        self
    }

    /// The title as runs: the parts that matched the query are accented.
    pub fn title(mut self, runs: Vec<MarqueeRun>) -> Self {
        self.title = runs;
        self
    }

    /// The subtitle as runs.
    pub fn subtitle(mut self, runs: Vec<MarqueeRun>) -> Self {
        self.subtitle = runs;
        self
    }

    /// What the subtitle shows before it scrolls, when that is not all of it (a path with the unmatched middle taken out).
    pub fn rest_subtitle(mut self, runs: Vec<MarqueeRun>) -> Self {
        self.rest_subtitle = Some(runs);
        self
    }

    /// The subtitle held scrolled by this many pixels (a wheel turned over it).
    pub fn subtitle_scrolled(mut self, offset: f32) -> Self {
        self.subtitle_offset = Some(offset);
        self
    }

    /// The source's name under a weather row, and in a muted line.
    pub fn provider(mut self, provider: impl Into<String>) -> Self {
        self.provider = provider.into();
        self
    }

    /// The name of the search engine at the right of a web row.
    pub fn engine(mut self, engine: impl Into<String>) -> Self {
        self.engine = engine.into();
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Whether the row can be used now. A row that cannot (results are on their way, an activation is running) is drawn at
    /// 0.58 opacity, and its text does not scroll.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A preview is on offer on this row, and whether it is open.
    pub fn preview(mut self, preview: Option<RowPreview>) -> Self {
        self.preview = preview;
        self
    }

    /// The chevron slides in when the row is selected, instead of appearing.
    pub fn entrance(mut self, entrance: bool) -> Self {
        self.entrance = entrance;
        self
    }

    /// What a screen reader says: the title, and the subtitle after a comma.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
}

/// The small text of a featured row and the engine label: 11 px (`Theme.fontSmall - 1`).
const LABEL: TextStyle = TextStyle {
    size: TextSize::Xs,
    ..DESK_CAPTION
};

/// A featured row's headline: the calculator's answer, 23 px semibold in the accent.
const ANSWER: TextStyle = TextStyle {
    size: TextSize::Answer,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Desk(DeskPaint::Accent),
    ..DESK_TEXT
};

fn lerp(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

/// The text of `runs`, joined.
fn joined(runs: &[MarqueeRun]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

impl Component for SearchRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let height = self.kind.height();
        let web = self.kind == RowKind::Web;
        let featured = matches!(self.kind, RowKind::Calculation | RowKind::Weather);
        let flat = tokens.reduce_transparency;

        // The chevron's entrance (`SearchResult.qml:23-37`): it is there at once unless the owner claimed a
        // entrance for this selection, and goes at once when the row is deselected.
        let target = if self.selected { 1.0 } else { 0.0 };
        // A row that mounts selected with an entrance asked for starts hidden and slides in, as a new delegate does; a row
        // that was there slides in when it becomes selected and goes at once when it is not.
        let shown = use_tween_with(
            if self.selected && self.entrance {
                0.0
            } else {
                target
            },
            target,
            if self.selected {
                DeskMotion::SearchEntrance.duration(&tokens)
            } else {
                0
            },
            DeskMotion::SearchEntrance.curve().function(),
        );
        // The preview label and the chevron move over 180 ms when the preview opens (`:381-419`).
        let offered = self.selected && self.preview.is_some();
        let open = offered && self.preview.as_ref().is_some_and(|preview| preview.open);
        let slide = use_tween_curve(
            if open { 1.0 } else { 0.0 },
            DeskMotion::PreviewFade.duration(&tokens),
            DeskMotion::PreviewFade.curve(),
        );

        // The selected row is a 1 px ring of `searchSelectionOutline` with the selection fill inside it
        // (`SearchResult.qml:266-274`). A Qt `Rectangle` with a border fills only inside the border, so the ring is
        // composited over what is behind the row and not over the fill: the ring is a frame that paints no fill and the
        // fill sits in a box 1 px in, as `card_frame` does for a popup card.
        let surface = {
            let row = rect()
                .width(Size::fill())
                .height(Size::px(height))
                .tw(&tokens, &[rounded(Radius::Control)])
                .maybe(self.selected, |row| {
                    row.tw(&tokens, &[p(space::EDGE)])
                        .border(
                            Border::new()
                                .fill(DeskPaint::SearchSelectionOutline.color(&tokens))
                                .width(1.0)
                                .alignment(BorderAlignment::Inner),
                        )
                        .child(rect().width(Size::fill()).height(Size::fill()).tw(
                            &tokens,
                            &[
                                bg(paint(DeskPaint::Selection)),
                                rounded_by(Radius::Control, -space::EDGE.fixed_px()),
                            ],
                        ))
                });
            row
        };

        let content: Element = if featured {
            self.featured(&tokens, height)
        } else {
            self.standard(&tokens, height, web, shown, slide, offered)
        };

        rect()
            .component("SearchRow")
            .a11y_alt(self.name.clone())
            .width(Size::fill())
            .height(Size::px(height))
            .maybe(!self.enabled && !flat, |row| row.opacity(0.58))
            .child(surface)
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::px(height))
                    .child(content),
            )
    }
}

/// The icon the Files app shows for the file or folder at `path`, found from its name alone.
pub(crate) fn file_icon_of(path: &str, folder: bool) -> FileIcon {
    if folder {
        return FileIcon::for_kind(FileKind::Folder);
    }
    FileIcon::for_name(path.rsplit('/').next().unwrap_or(path))
}

/// A row's icon in a square of `edge` pixels.
pub(crate) fn picture_of(icon: &RowIcon, tokens: &crate::theme::Tokens, edge: f32) -> Element {
    let slot = rect().width(Size::px(edge)).height(Size::px(edge));
    match icon {
        RowIcon::Symbolic(name) => slot
            .child(
                symbolic_icon(name.clone())
                    .size(IconSize::Control)
                    .paint(paint(DeskPaint::Muted))
                    .edge(edge),
            )
            .into_element(),
        RowIcon::App(name) => slot
            .child(app_icon(name.clone(), IconSize::App).edge(edge))
            .into_element(),
        RowIcon::File {
            path,
            folder,
            picture,
        } => {
            let px = edge.round() as u16;
            let icon = file_icon_view(tokens, &file_icon_of(path, *folder), px, false);
            match picture {
                Some(png) => slot
                    .child(cached_picture(tokens, png.clone(), px, icon))
                    .into_element(),
                None => slot.child(icon).into_element(),
            }
        }
        RowIcon::Mark(bytes) => slot
            .child(
                SvgViewer::new(ImageSource::from((bytes.as_ptr() as usize, *bytes)))
                    .width(Size::px(edge))
                    .height(Size::px(edge)),
            )
            .into_element(),
    }
}

impl SearchRow {
    fn standard(
        &self,
        tokens: &crate::theme::Tokens,
        height: f32,
        web: bool,
        shown: f32,
        slide: f32,
        offered: bool,
    ) -> Element {
        let edge = if web { 20.0 } else { 34.0 };
        let left = if web { 21.0 } else { 14.0 };
        let engine_width = if web {
            text_width(&self.engine, LABEL).min(100.0)
        } else {
            0.0
        };
        let label_width = self
            .preview
            .as_ref()
            .map_or(0.0, |preview| text_width(&preview.label, LABEL));
        let reserve = if web {
            engine_width + 26.0
        } else if offered {
            PREVIEW_RESERVE
        } else {
            34.0
        };
        let title = marquee_text(joined(&self.title))
            .runs(self.title.clone())
            .style(DESK_TEXT_MEDIUM)
            .active(self.selected && self.enabled);
        let mut column = rect()
            .width(Size::flex(1.0))
            .tw(tokens, &[flex_col(), gap(S0_5)])
            .child(title);
        if !web && !self.subtitle.is_empty() {
            let mut subtitle = marquee_text(joined(&self.subtitle))
                .runs(self.subtitle.clone())
                .style(DESK_CAPTION)
                .active(self.selected && self.enabled);
            if let Some(rest) = &self.rest_subtitle {
                subtitle = subtitle.rest_runs(rest.clone());
            }
            if let Some(offset) = self.subtitle_offset {
                subtitle = subtitle.scrolled(offset);
            }
            column = column.child(subtitle);
        }
        let mut row = rect()
            .width(Size::fill())
            .height(Size::px(height))
            .tw(tokens, &[flex_row(), items(Align::Center)])
            .child(rect().width(Size::px(left)))
            .child(picture_of(&self.icon, tokens, edge))
            .child(rect().width(Size::px(if web { 19.0 } else { 12.0 })))
            .child(column)
            .child(rect().width(Size::px(reserve)));
        // The chevron: 16 px, its right edge 14 px in from the row's. It slides in from 24 px to the left and, once the
        // preview is open, moves left of its label and turns round.
        if !web && shown > 0.0 {
            let right = lerp(14.0, 14.0 + label_width + 8.0, slide) + 24.0 * (1.0 - shown);
            let chevron = rect()
                .position(
                    Position::new_absolute()
                        .top((height - 16.0) / 2.0)
                        .right(right),
                )
                .opacity(shown)
                .rotate(180.0 * slide)
                .child(
                    symbolic_icon("go-next-symbolic")
                        .size(IconSize::Control)
                        .paint(paint(DeskPaint::Muted)),
                );
            row = row.child(chevron);
        }
        if let (true, Some(preview)) = (offered, &self.preview) {
            let right = 14.0 + 24.0 * (1.0 - slide);
            row = row.child(
                rect()
                    .position(
                        Position::new_absolute()
                            .top((height - LABEL.size.px() * LABEL.leading) / 2.0)
                            .right(right),
                    )
                    .child(
                        LABEL
                            .in_ink(Ink::Desk(DeskPaint::Muted))
                            .label(tokens, preview.label.clone())
                            .max_lines(1),
                    ),
            );
        }
        if web {
            row = row.child(
                rect()
                    .position(
                        Position::new_absolute()
                            .top((height - LABEL.size.px() * LABEL.leading) / 2.0)
                            .right(14.0),
                    )
                    .width(Size::px(engine_width))
                    .child(
                        LABEL
                            .in_ink(Ink::Desk(DeskPaint::Muted))
                            .label(tokens, self.engine.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            );
        }
        row.into_element()
    }

    /// A calculation or the weather (`SearchResult.qml:460-531`).
    fn featured(&self, tokens: &crate::theme::Tokens, height: f32) -> Element {
        let calculation = self.kind == RowKind::Calculation;
        let edge = if calculation { 50.0 } else { 46.0 };
        let runs = |style: TextStyle, runs: &[MarqueeRun]| -> Paragraph {
            style.styled_runs(
                tokens,
                runs.iter().map(|run| {
                    (
                        if run.accent {
                            TextStyle {
                                weight: FontWeight::BOLD,
                                ink: Ink::Desk(DeskPaint::Accent),
                                ..style
                            }
                        } else {
                            style
                        },
                        run.text.clone(),
                    )
                }),
            )
        };
        let mut column = rect().width(Size::flex(1.0)).tw(
            tokens,
            &[flex_col(), gap(if calculation { S0 } else { S0_5 })],
        );
        if calculation {
            column = column
                .child(
                    runs(ANSWER, &self.title)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .child(
                    runs(DESK_CAPTION, &self.subtitle)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                );
        } else {
            let provider_ink = if self.selected {
                DeskPaint::Accent
            } else {
                DeskPaint::Muted
            };
            column = column
                .child(
                    runs(
                        TextStyle {
                            weight: FontWeight::SEMI_BOLD,
                            ..LABEL
                        },
                        &self.title,
                    )
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
                )
                .child(runs(DESK_TEXT, &self.subtitle).max_lines(2))
                .child(
                    LABEL
                        .in_ink(Ink::Desk(provider_ink))
                        .label(tokens, self.provider.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                );
        }
        rect()
            .width(Size::fill())
            .height(Size::px(height))
            .tw(tokens, &[flex_row(), items(Align::Center)])
            .child(rect().width(Size::px(14.0)))
            .child(picture_of(&self.icon, tokens, edge))
            .child(rect().width(Size::px(14.0)))
            .child(column)
            .child(rect().width(Size::px(16.0)))
            .into_element()
    }
}
