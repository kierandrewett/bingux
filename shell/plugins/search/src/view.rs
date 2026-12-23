//! What the card shows, as plain data the tree draws: the model's state turned into rows with their icons, runs and labels.

use std::path::PathBuf;

use bingux_ui::desktop::{MarqueeRun, RowIcon, RowKind, RowPreview, StateMessage, StateTone};
use bingux_ui::style::{DESK_CAPTION, DESK_TEXT_MEDIUM};

use crate::groups;
use crate::layout::{self, Area};
use crate::mask;
use crate::model::{Body, Model, Row};
use crate::protocol::{Kind, SearchResult};
use crate::words;

/// The search engine's mark at a web row (`icons/duckduckgo.svg`).
const ENGINE_MARK: &[u8] = include_bytes!("../assets/duckduckgo.svg");

/// What the message under the field says.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyView {
    pub tone: StateTone,
    pub icon: &'static str,
    pub title: String,
    pub detail: String,
    /// The label of the button, when the message has one.
    pub action: Option<&'static str>,
}

impl BodyView {
    /// How tall the message is: 12 px inside, a 13 px title, a 12 px detail 4 px under it, and a 36 px button 4 px under that.
    pub fn height(&self) -> f64 {
        let mut height = f64::from(StateMessage::bare_height());
        if !self.detail.is_empty() {
            height += f64::from(StateMessage::detail_height());
        }
        if self.action.is_some() {
            height += 4.0 + 36.0;
        }
        height
    }
}

/// One row of the list as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    /// The result's id, which keeps the row's identity while the list changes.
    pub id: String,
    /// The group header above the row.
    pub header: Option<String>,
    pub kind: RowKind,
    pub icon: RowIcon,
    pub title: Vec<MarqueeRun>,
    pub subtitle: Vec<MarqueeRun>,
    pub rest_subtitle: Option<Vec<MarqueeRun>>,
    /// How far the wheel scrolled the path line, when it did.
    pub subtitle_offset: Option<f32>,
    pub provider: String,
    pub engine: String,
    pub selected: bool,
    pub enabled: bool,
    pub preview: Option<RowPreview>,
    /// The chevron slides in when this row appears selected: its selection was just claimed.
    pub entrance: bool,
    pub name: String,
    /// What an activation that failed says, under the row.
    pub failure: Option<String>,
}

impl RowView {
    /// The height of the row's box: the header above it, the failure line under it.
    pub fn box_height(&self) -> f64 {
        layout::row_height(self.kind, self.header.is_some(), self.failure.is_some())
    }
}

/// Everything the card draws.
#[derive(Clone, Debug, PartialEq)]
pub struct CardView {
    pub placeholder: String,
    pub status: String,
    pub hint: String,
    pub read_only: bool,
    pub body: Option<BodyView>,
    pub rows: Vec<RowView>,
    pub list_height: f64,
    pub scroll: f64,
}

/// The body message for a state.
pub fn body_view(model: &Model) -> Option<BodyView> {
    let body = model.body()?;
    Some(match body {
        Body::Offline => BodyView {
            tone: StateTone::Warning,
            icon: "network-offline-symbolic",
            title: words::NOT_AVAILABLE.to_owned(),
            detail: words::RECONNECTING.to_owned(),
            action: None,
        },
        Body::Empty => BodyView {
            tone: StateTone::Neutral,
            icon: "system-search-symbolic",
            title: words::NO_RESULTS.to_owned(),
            detail: words::TRY_ANOTHER.to_owned(),
            action: None,
        },
        Body::Error => BodyView {
            tone: StateTone::Danger,
            icon: "dialog-error-symbolic",
            title: words::without_period(model.failure().message()).to_owned(),
            detail: String::new(),
            action: (!model.text().trim().is_empty()).then_some(words::TRY_AGAIN),
        },
        Body::Partial => BodyView {
            tone: StateTone::Warning,
            icon: "dialog-warning-symbolic",
            title: words::without_period(model.failure().message()).to_owned(),
            detail: String::new(),
            action: None,
        },
    })
}

/// The path of the file a result stands for, when it is one: a result of the files provider whose subtitle is an absolute path.
pub fn file_path(result: &SearchResult) -> Option<&str> {
    (result.provider_id == "files"
        && matches!(result.kind, Kind::File | Kind::Folder)
        && result.subtitle.starts_with('/'))
    .then_some(result.subtitle.as_str())
}

/// The icon a row shows (`SearchResult.activationIconSource`), with the picture of a file where `picture` has one.
fn icon_of(row: &Row, picture: &dyn Fn(&str) -> Option<PathBuf>) -> RowIcon {
    let result = &row.result;
    let web = matches!(result.provider_id.as_str(), "web" | "web-suggestions");
    let file = file_path(result).is_some();
    let featured = matches!(row.kind, RowKind::Calculation | RowKind::Weather);
    let default = match result.kind {
        Kind::Application => "application-x-executable",
        Kind::Folder => "folder",
        Kind::File => "text-x-generic",
        Kind::Calculation => "accessories-calculator",
        Kind::Weather => "weather-clear",
        Kind::Chat => "help-browser-symbolic",
        Kind::Action => "system-run-symbolic",
        Kind::Command | Kind::Database => "system-search-symbolic",
    };
    if web {
        return RowIcon::Mark(ENGINE_MARK);
    }
    if file {
        return RowIcon::File {
            path: result.subtitle.clone(),
            folder: result.kind == Kind::Folder,
            picture: picture(&result.subtitle),
        };
    }
    let name = if result.icon.is_empty() {
        default
    } else {
        result.icon.as_str()
    };
    if featured
        || result.icon.ends_with("-symbolic")
        || default.ends_with("-symbolic") && result.icon.is_empty()
    {
        let symbolic = if name.ends_with("-symbolic") {
            name.to_owned()
        } else {
            format!("{name}-symbolic")
        };
        return RowIcon::Symbolic(symbolic);
    }
    RowIcon::App(name.to_owned())
}

/// The width a row's subtitle has: the card's inner width less the icon, the gaps and the right reserve.
fn subtitle_width(area: &Area, reserve: f64) -> f32 {
    let inner = area.card_width() - layout::PADDING * 2.0;
    (inner - 14.0 - 34.0 - 12.0 - reserve).max(0.0) as f32
}

/// How far the path line of row `index` runs past its room, as the wheel may scroll it (`MarqueeText.overflow`).
pub fn subtitle_overflow(model: &Model, index: usize) -> f64 {
    let Some(row) = model.rows().get(index) else {
        return 0.0;
    };
    if row.kind != RowKind::Standard {
        return 0.0;
    }
    let previewable = model.selected() == Some(index) && model.can_preview(&row.result);
    let reserve = if previewable {
        f64::from(bingux_ui::desktop::PREVIEW_RESERVE)
    } else {
        34.0
    };
    let runs = mask::highlighted(&row.result.subtitle, model.text());
    let width = bingux_ui::desktop::run_width(&runs, DESK_CAPTION);
    f64::from((width - subtitle_width(&model.area(), reserve)).max(0.0))
}

/// What the card draws for the model's state. The model claims the chevron entrance of the selected row.
pub fn card_view(model: &mut Model, picture: &dyn Fn(&str) -> Option<PathBuf>) -> CardView {
    let entering = model
        .selected()
        .filter(|selected| model.claim_chevron(*selected));
    let query = model.text().to_owned();
    let enabled = model.rows_enabled();
    let selected = model.selected();
    let area = model.area();
    let failure = model
        .row_failure()
        .map(|(id, message)| (id.to_owned(), message.to_owned()));
    let preview_label = if model.preview_open() {
        words::HIDE
    } else {
        words::PREVIEW
    };
    let path_offset = selected.and_then(|index| model.path_offset(index));
    let mut rows = Vec::with_capacity(model.rows().len());
    for (index, row) in model.rows().iter().enumerate() {
        let result = &row.result;
        let is_selected = selected == Some(index);
        let previewable = is_selected && model.can_preview(result);
        let title = mask::highlighted(&result.title, &query);
        let mut subtitle = mask::highlighted(&result.subtitle, &query);
        let mut rest = None;
        if matches!(result.kind, Kind::File | Kind::Folder) && row.kind == RowKind::Standard {
            let reserve = if previewable {
                f64::from(bingux_ui::desktop::PREVIEW_RESERVE)
            } else {
                34.0
            };
            let available = subtitle_width(&area, reserve);
            let compact = mask::compact_path(&result.subtitle, &query, available, &|runs| {
                bingux_ui::desktop::run_width(runs, DESK_CAPTION)
            });
            if compact != subtitle {
                rest = Some(compact);
            }
        } else if row.kind == RowKind::Standard {
            subtitle = mask::highlighted(&result.subtitle, &query);
        }
        let _ = DESK_TEXT_MEDIUM;
        rows.push(RowView {
            id: result.result_id.clone(),
            header: row.first_in_group.then(|| groups::label(&row.group)),
            kind: row.kind,
            icon: icon_of(row, picture),
            title,
            subtitle,
            rest_subtitle: rest,
            subtitle_offset: path_offset
                .filter(|_| is_selected)
                .map(|offset| offset as f32),
            provider: words::provider_label(&result.provider_id),
            engine: words::ENGINE.to_owned(),
            selected: is_selected,
            enabled,
            preview: previewable.then(|| RowPreview {
                label: preview_label.to_owned(),
                open: model.preview_open(),
            }),
            entrance: entering == Some(index),
            name: if result.subtitle.is_empty() {
                result.title.clone()
            } else {
                format!("{}, {}", result.title, result.subtitle)
            },
            failure: failure
                .as_ref()
                .filter(|(id, _)| *id == result.result_id)
                .map(|(_, message)| message.clone()),
        });
    }
    CardView {
        placeholder: words::PLACEHOLDER.to_owned(),
        status: model.status().to_owned(),
        hint: model.hint(),
        read_only: model.read_only(),
        body: body_view(model),
        rows,
        list_height: model.list_height(),
        scroll: model.scroll(),
    }
}
