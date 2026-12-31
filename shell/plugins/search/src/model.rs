//! What the search card is doing: the text, the rows, the selection, an activation and the preview (`SearchOverlay.qml`).
//!
//! The model is a state machine with no clock and no threads: callers say what happened (a key, the daemon's records, the
//! time) and read what to draw ([`crate::view`]) and what to do ([`Out`]). It talks to the daemon through [`Wire`], so a test
//! stands in for it. Everything in the QML's `SearchOverlay` that is logic lives here; what it drew is the tree's.
//!
//! What the QML kept in flags is declared: whether the card is open ([`Life`]), what an activation is doing
//! ([`Activation`]), and what is wrong ([`Failure`]).

use std::time::{Duration, Instant};

use bingux_ui::desktop::{FieldAction, FieldReading, RowKind};
use bingux_ui::style::{DESK_CAPTION, DESK_TEXT_MEDIUM, SizeClass};
use bingux_ui::wheel::WheelStep;

use crate::daemon::{State as Connection, Wire};
use crate::groups;
use crate::layout::{self, Area, Rows};
use crate::protocol::{Code, Kind, RESULT_LIMIT, Record, SearchResult, is_valid_query};
use crate::words;

/// How long an activation may take before it is called failed (`Theme.launchTimeout`).
pub const LAUNCH_TIMEOUT: Duration = Duration::from_millis(3000);
/// How long after a change the previews of the rows near the selection are asked for in advance.
pub const PRELOAD_DELAY: Duration = Duration::from_millis(160);
/// The most previews asked for in advance.
const PRELOAD_AT_MOST: usize = 6;

/// The extensions of the files that have a preview (`SearchOverlay.canPreview`).
const PREVIEW_EXTENSIONS: &[&str] = &[
    "zip", "tar", "tgz", "gz", "bz2", "xz", "epub", "eml", "tsv", "doc", "docx", "odt", "rtf",
    "ppt", "pptx", "odp", "xls", "xlsx", "ods", "db", "db3", "sqlite", "sqlite3", "mp4", "mkv",
    "webm", "mov", "avi", "m4v", "mpg", "mpeg", "ogv", "mp3", "flac", "ogg", "wav", "m4a", "opus",
    "markdown", "pdf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "svg", "avif",
    "heic", "txt", "md", "log", "csv", "json", "yaml", "yml", "toml", "ini", "conf", "xml", "html",
    "htm", "css", "js", "ts", "py", "rs", "c", "h", "sh", "nix", "qml", "jsx", "tsx", "cpp", "hpp",
    "go", "rb", "java", "kt", "swift", "bash", "zsh", "scss", "sql",
];

fn has_preview_extension(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        PREVIEW_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
    })
}

/// Where the card is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Hidden,
    Open,
}

/// What is being activated: the row, where it was clicked (the launch effect starts there), and since when.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub result: SearchResult,
    pub click: Option<(f64, f64)>,
    pub since: Instant,
}

/// What an activation is doing (`activationPending` and the request behind it).
#[derive(Clone, Debug, PartialEq)]
pub enum Activation {
    Idle,
    /// The launch feedback was asked for; the daemon is asked once it has answered.
    Starting {
        token: String,
        launch: Launch,
    },
    /// The daemon was asked, and has not answered.
    Waiting {
        request: String,
        launch: Launch,
    },
}

impl Activation {
    fn launch(&self) -> Option<&Launch> {
        match self {
            Activation::Idle => None,
            Activation::Starting { launch, .. } | Activation::Waiting { launch, .. } => {
                Some(launch)
            }
        }
    }
}

/// What went wrong with the last query or activation (`queryError`, `failedResultId`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    None,
    /// A query failed: the message, which is also what the body shows with no rows.
    Query(String),
    /// An activation failed: the message sits on the row of that result.
    Row {
        result_id: String,
        message: String,
    },
}

impl Failure {
    pub fn message(&self) -> &str {
        match self {
            Failure::None => "",
            Failure::Query(message) | Failure::Row { message, .. } => message,
        }
    }
}

/// The message the body shows under the field (`bodyState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// The daemon is not connected.
    Offline,
    /// The query failed and there is nothing to list.
    Error,
    /// Rows are shown and some sources failed.
    Partial,
    /// A finished query found nothing.
    Empty,
}

/// What a key does, once the host's keys are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    /// Shift+Tab.
    Back,
    Tab,
    Return,
    Escape,
    Left,
    Right,
    SelectAll,
    Menu,
}

/// What a row's launch effect needs to start: the result, and where its icon is in the card.
#[derive(Clone, Debug, PartialEq)]
pub struct Launched {
    pub result: SearchResult,
    /// The centre the icon grows from, in the card's own coordinates: the click, or the icon's own centre.
    pub from: (f64, f64),
    /// The icon's size in logical pixels.
    pub edge: f64,
}

/// What the model asks the plugin to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Act on the input field.
    Field(FieldAction),
    /// Tell the compositor an application is about to start, so it can show feedback until its window maps.
    FeedbackBegin {
        token: String,
        name: String,
    },
    FeedbackEnd(String),
    /// The dock shows an application as starting.
    DockStart {
        id: String,
        name: String,
    },
    DockEnd(String),
    /// Close the card; `launched` is the icon to grow while it goes, when an activation completed.
    Close {
        launched: Option<Launched>,
    },
    /// Prepare these files' previews in advance.
    Preload(Vec<String>),
    /// Open the menu of an application row at a point of the card.
    AppMenu {
        result: SearchResult,
        at: (f64, f64),
    },
}

/// One row of the list as the model knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub result: SearchResult,
    pub group: String,
    pub first_in_group: bool,
    pub kind: RowKind,
}

/// The pointer's hold on the rows: a row takes the mouse only after the pointer moved over it since the rows last changed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pointer {
    last: Option<(f64, f64)>,
    row: Option<usize>,
}

/// The card's state.
pub struct Model {
    life: Life,
    text: String,
    field: FieldReading,
    connection: Connection,
    results: Vec<SearchResult>,
    rows: Vec<Row>,
    selected: Option<usize>,
    keyboard_selection: bool,
    awaiting: bool,
    complete: bool,
    request: Option<String>,
    activation: Activation,
    failure: Failure,
    preview_open: bool,
    last_chevron: Option<usize>,
    scroll: f64,
    pointer: Pointer,
    /// The card is moving or the list is scrolling: the rows do not hear the pointer.
    blocked: bool,
    menu_open: bool,
    /// The path of a row the wheel scrolled: the row's index and id, and how far (`MarqueeText.scrollBy`).
    path_scroll: Option<(usize, String, f64)>,
    out: Vec<Out>,
    preload_due: Option<Instant>,
    previews_enabled: bool,
    area: Area,
    /// How many activations have started: what makes each launch feedback token its own.
    launches: u64,
}

/// The kind of row a result is drawn as (`SearchResult.rowHeight`).
fn row_kind(result: &SearchResult) -> RowKind {
    if matches!(result.provider_id.as_str(), "web" | "web-suggestions") {
        RowKind::Web
    } else if result.kind == Kind::Calculation {
        RowKind::Calculation
    } else if result.kind == Kind::Weather {
        RowKind::Weather
    } else {
        RowKind::Standard
    }
}

fn rows_of(ordered: &[SearchResult]) -> Vec<Row> {
    let mut previous: Option<String> = None;
    ordered
        .iter()
        .map(|result| {
            let group = groups::key(result);
            let first = previous.as_deref() != Some(group.as_str());
            previous = Some(group.clone());
            Row {
                kind: row_kind(result),
                result: result.clone(),
                group,
                first_in_group: first,
            }
        })
        .collect()
}

/// `compareResults`: the higher score first, then the provider, the title and the id.
fn compare_results(left: &SearchResult, right: &SearchResult) -> std::cmp::Ordering {
    right
        .score
        .partial_cmp(&left.score)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| left.provider_id.cmp(&right.provider_id))
        .then_with(|| left.title.cmp(&right.title))
        .then_with(|| left.result_id.cmp(&right.result_id))
}

impl Model {
    /// A card that is closed, on an output of `area`.
    pub fn new(area: Area, previews_enabled: bool) -> Self {
        Self {
            life: Life::Hidden,
            text: String::new(),
            field: FieldReading::default(),
            connection: Connection::Connecting,
            results: Vec::new(),
            rows: Vec::new(),
            selected: None,
            keyboard_selection: false,
            awaiting: false,
            complete: false,
            request: None,
            activation: Activation::Idle,
            failure: Failure::None,
            preview_open: false,
            last_chevron: None,
            scroll: 0.0,
            pointer: Pointer::default(),
            blocked: false,
            menu_open: false,
            path_scroll: None,
            out: Vec::new(),
            preload_due: None,
            previews_enabled,
            area,
            launches: 0,
        }
    }

    // ---- reading ----------------------------------------------------------------------------------------------------

    pub fn life(&self) -> Life {
        self.life
    }

    pub fn is_open(&self) -> bool {
        self.life == Life::Open
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn area(&self) -> Area {
        self.area
    }

    pub fn set_area(&mut self, area: Area) {
        self.area = area;
    }

    pub fn set_previews(&mut self, enabled: bool) {
        self.previews_enabled = enabled;
        if !enabled {
            self.preview_open = false;
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_result(&self) -> Option<&SearchResult> {
        self.selected
            .and_then(|index| self.rows.get(index))
            .map(|row| &row.result)
    }

    pub fn failure(&self) -> &Failure {
        &self.failure
    }

    pub fn activation(&self) -> &Activation {
        &self.activation
    }

    pub fn preview_open(&self) -> bool {
        self.preview_open
    }

    pub fn scroll(&self) -> f64 {
        self.scroll
    }

    pub fn field(&self) -> FieldReading {
        self.field
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn set_menu_open(&mut self, open: bool) {
        self.menu_open = open;
        self.pointer.row = None;
    }

    /// The daemon is connected.
    pub fn service_ready(&self) -> bool {
        self.connection == Connection::Ready
    }

    /// `commandMode`: the text starts with `>`.
    pub fn command_mode(&self) -> bool {
        self.text.trim().starts_with('>')
    }

    /// An activation is running.
    pub fn activating(&self) -> bool {
        self.activation != Activation::Idle
    }

    /// Whether a row may be used now (`activationEnabled`): not while results are awaited or an activation is running.
    pub fn rows_enabled(&self) -> bool {
        !self.awaiting && !self.activating() && self.is_open()
    }

    /// The query is running: sent and not answered completely.
    fn loading(&self) -> bool {
        self.request.is_some() && !self.complete
    }

    fn has_query(&self) -> bool {
        !self.text.trim().is_empty()
    }

    /// The text may not be edited (`readOnly`).
    pub fn read_only(&self) -> bool {
        self.activating() || !self.is_open()
    }

    /// The word at the right of the field (`inlineStatusText`).
    pub fn status(&self) -> &'static str {
        if !self.service_ready() || !self.failure.message().is_empty() {
            ""
        } else if self.activating() {
            words::OPENING
        } else if self.loading() && self.rows.is_empty() {
            words::SEARCHING
        } else {
            ""
        }
    }

    /// The message under the field (`bodyState`).
    pub fn body(&self) -> Option<Body> {
        let failed = !self.failure.message().is_empty();
        if !self.service_ready() {
            Some(Body::Offline)
        } else if failed && self.rows.is_empty() {
            Some(Body::Error)
        } else if failed && !matches!(self.failure, Failure::Row { .. }) {
            Some(Body::Partial)
        } else if !failed
            && self.complete
            && self.results.is_empty()
            && self.has_query()
            && !self.activating()
        {
            Some(Body::Empty)
        } else {
            None
        }
    }

    /// The failure that sits on a row, as the row's id and message.
    pub fn row_failure(&self) -> Option<(&str, &str)> {
        match &self.failure {
            Failure::Row { result_id, message } => Some((result_id, message)),
            _ => None,
        }
    }

    /// The faint rest of the selected title after the typed text (`inputHint`), when the card shows one.
    pub fn hint(&self) -> String {
        if self.awaiting || self.command_mode() || self.text.is_empty() {
            return String::new();
        }
        let Some(title) = self
            .selected_result()
            .map(|result| result.title.as_str())
            .filter(|title| !title.is_empty())
        else {
            return String::new();
        };
        let typed = self.text.chars().count();
        let starts = title.to_lowercase().starts_with(&self.text.to_lowercase());
        if starts {
            title.chars().skip(typed).collect()
        } else {
            format!("  ·  {title}")
        }
    }

    /// Whether the selected row's file can be previewed (`previewResult`).
    pub fn previewable(&self) -> Option<&SearchResult> {
        let result = self.selected_result()?;
        self.can_preview(result).then_some(result)
    }

    /// `canPreview`: previews are on, the result is a file of the files provider at an absolute path with a known extension.
    pub fn can_preview(&self, result: &SearchResult) -> bool {
        self.previews_enabled
            && result.provider_id == "files"
            && result.kind == Kind::File
            && result.subtitle.starts_with('/')
            && has_preview_extension(&result.subtitle)
    }

    /// The files whose previews are worth preparing: the previewable rows nearest the selection, at most six.
    fn preload_candidates(&self) -> Vec<String> {
        if !self.is_open() {
            return Vec::new();
        }
        let centre = self.selected.unwrap_or(0) as i64;
        let mut near: Vec<(i64, &SearchResult)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.can_preview(&row.result))
            .map(|(index, row)| ((index as i64 - centre).abs(), &row.result))
            .collect();
        near.sort_by_key(|(distance, _)| *distance);
        near.into_iter()
            .take(PRELOAD_AT_MOST)
            .map(|(_, result)| result.subtitle.clone())
            .collect()
    }

    fn schedule_preload(&mut self, now: Instant) {
        self.preload_due = Some(now + PRELOAD_DELAY);
    }

    // ---- layout -----------------------------------------------------------------------------------------------------

    /// The heights of the boxes of the rows.
    pub fn row_heights(&self) -> Vec<f64> {
        self.rows
            .iter()
            .map(|row| {
                let failed = self
                    .row_failure()
                    .is_some_and(|(id, _)| id == row.result.result_id);
                layout::row_height(row.kind, row.first_in_group, failed)
            })
            .collect()
    }

    pub fn row_layout(&self) -> Rows {
        Rows::of(&self.row_heights())
    }

    /// How tall the list is (`resultsList.Layout.preferredHeight`).
    pub fn list_height(&self) -> f64 {
        if self.rows.is_empty() {
            return 0.0;
        }
        self.row_layout()
            .content
            .min(layout::LIST_MAX)
            .min(self.area.list_height())
    }

    /// How tall the card wants to be: the field, the body message and the list, and the card's inset twice.
    pub fn card_height(&self, body_height: f64) -> f64 {
        let mut content = f64::from(bingux_ui::desktop::input_height());
        if self.body().is_some() && self.is_open() {
            content += layout::COLUMN_GAP + body_height;
        }
        let list = self.list_height();
        if list > 0.0 {
            content += layout::COLUMN_GAP + list;
        }
        (content + layout::PADDING * 2.0).min(self.area.usable_height())
    }

    /// Where the list starts in the card: under the field, and under the body message if there is one.
    fn list_top(&self, body_height: f64) -> f64 {
        let mut top =
            layout::PADDING + f64::from(bingux_ui::desktop::input_height()) + layout::COLUMN_GAP;
        if self.body().is_some() {
            top += body_height + layout::COLUMN_GAP;
        }
        top
    }

    // ---- opening and closing ----------------------------------------------------------------------------------------

    /// Opens the card with nothing in it (`showSearch`).
    pub fn open(&mut self, wire: &mut dyn Wire) {
        if self.life == Life::Open {
            return;
        }
        self.cancel_requests(wire);
        self.reset();
        self.life = Life::Open;
        self.last_chevron = None;
        self.out.push(Out::Field(FieldAction::Focus));
    }

    /// Closes the card (`closeSearch`): what is in flight is cancelled and the dock and the compositor are told a launch is not
    /// going on, unless `launched`: then the application's own window ends the feedback.
    pub fn close(&mut self, wire: &mut dyn Wire, launched: Option<Launched>) {
        if self.life == Life::Hidden {
            return;
        }
        if launched.is_some() {
            self.activation = Activation::Idle;
        } else {
            self.end_launch();
        }
        self.cancel_requests(wire);
        self.reset();
        self.life = Life::Hidden;
        self.out.push(Out::Close { launched });
    }

    fn reset(&mut self) {
        self.text.clear();
        self.field = FieldReading::default();
        self.results.clear();
        self.rows.clear();
        self.selected = None;
        self.keyboard_selection = false;
        self.awaiting = false;
        self.complete = false;
        self.request = None;
        self.activation = Activation::Idle;
        self.failure = Failure::None;
        self.preview_open = false;
        self.scroll = 0.0;
        self.pointer = Pointer::default();
        self.menu_open = false;
        self.blocked = false;
        self.preload_due = None;
    }

    fn cancel_requests(&mut self, wire: &mut dyn Wire) {
        if let Some(request) = self.request.take() {
            wire.cancel(&request);
        }
        if let Activation::Waiting { request, .. } = &self.activation {
            wire.cancel(request);
        }
    }

    /// Ends the launch feedback and the dock's pill of an activation that did not go through.
    fn end_launch(&mut self) {
        match std::mem::replace(&mut self.activation, Activation::Idle) {
            Activation::Idle => {}
            Activation::Starting { token, launch } => {
                self.out.push(Out::FeedbackEnd(token));
                self.end_dock(&launch.result);
            }
            Activation::Waiting { launch, .. } => self.end_dock(&launch.result),
        }
    }

    fn end_dock(&mut self, result: &SearchResult) {
        if let Some(id) = &result.desktop_id {
            self.out.push(Out::DockEnd(id.clone()));
        }
    }

    // ---- text and results -------------------------------------------------------------------------------------------

    /// The field's text changed (`onTextChanged`: `submitQuery`).
    pub fn text_changed(&mut self, text: &str, wire: &mut dyn Wire, now: Instant) {
        if !self.is_open() || self.text == text {
            return;
        }
        self.text = text.to_owned();
        self.submit(wire, now);
    }

    /// Sends the query for the text (`submitQuery`).
    pub fn submit(&mut self, wire: &mut dyn Wire, now: Instant) {
        self.menu_open = false;
        self.failure = Failure::None;
        self.cancel_requests(wire);
        self.activation = Activation::Idle;
        self.results.clear();
        self.complete = false;
        self.keyboard_selection = false;
        self.awaiting = true;
        self.selected = (!self.rows.is_empty()).then_some(0);
        if !self.is_open() || self.text.is_empty() {
            self.clear_results();
            return;
        }
        let query = self.text.clone();
        if !is_valid_query(&query) {
            self.clear_results();
            let message = if query.trim().is_empty() {
                words::ENTER_TEXT
            } else {
                words::INVALID_TEXT
            };
            self.failure = Failure::Query(message.to_owned());
            return;
        }
        if !self.service_ready() {
            self.clear_results();
            return;
        }
        match wire.query(&query, RESULT_LIMIT) {
            Some(request) => self.request = Some(request),
            None => {
                self.clear_results();
                self.failure = Failure::Query(words::UNAVAILABLE.to_owned());
            }
        }
        self.schedule_preload(now);
    }

    fn clear_results(&mut self) {
        self.awaiting = false;
        self.keyboard_selection = false;
        self.results.clear();
        self.rows.clear();
        self.selected = None;
        self.complete = false;
        self.scroll = 0.0;
        self.pointer.row = None;
    }

    /// The daemon's connection changed (`onConnectionStateChanged`).
    pub fn connection_changed(&mut self, state: Connection, wire: &mut dyn Wire, now: Instant) {
        self.connection = state;
        if state != Connection::Ready {
            self.end_launch();
            self.request = None;
            self.failure = Failure::None;
            self.clear_results();
            return;
        }
        if self.is_open() && !self.text.is_empty() {
            self.submit(wire, now);
        }
    }

    /// A record from the daemon.
    pub fn record(&mut self, record: Record, wire: &mut dyn Wire, now: Instant) {
        match record {
            Record::Results {
                request_id,
                complete,
                results,
            } => {
                if self.request.as_deref() != Some(&request_id) || self.complete {
                    return;
                }
                self.merge(results, complete, now);
                self.complete = complete;
            }
            Record::Error { request_id, code } => self.request_failed(&request_id, code),
            Record::Activated { request_id } => {
                let launched = match &self.activation {
                    Activation::Waiting { request, launch } if *request == request_id => {
                        Some(launch.clone())
                    }
                    _ => None,
                };
                if let Some(launch) = launched {
                    let launched = self.launched(&launch);
                    self.close(wire, Some(launched));
                }
            }
            Record::Ignored => {}
        }
    }

    fn request_failed(&mut self, request_id: &str, code: Code) {
        if let Activation::Waiting { request, launch } = self.activation.clone()
            && request == request_id
        {
            self.end_launch();
            let result = launch.result;
            let message = if result.kind == Kind::Command {
                words::could_not_run(&result.title)
            } else {
                words::error_message(code).to_owned()
            };
            self.failure = Failure::Row {
                result_id: result.result_id,
                message,
            };
            return;
        }
        if self.request.as_deref() == Some(request_id) {
            if code == Code::ProviderFailed {
                self.failure = Failure::Query(words::SOURCES_UNAVAILABLE.to_owned());
                return;
            }
            self.request = None;
            self.clear_results();
            self.failure = Failure::Query(words::error_message(code).to_owned());
        }
    }

    /// `mergeResults`: new rows join the old by id, the list is sorted by score, cut to the limit and grouped.
    fn merge(&mut self, incoming: Vec<SearchResult>, complete: bool, now: Instant) {
        let selected_id = self
            .selected_result()
            .map(|result| result.result_id.clone());
        let mut merged = std::mem::take(&mut self.results);
        for result in incoming {
            if result.kind == Kind::Chat {
                continue;
            }
            match merged
                .iter_mut()
                .find(|existing| existing.result_id == result.result_id)
            {
                Some(existing) => *existing = result,
                None => merged.push(result),
            }
        }
        merged.sort_by(compare_results);
        merged.truncate(RESULT_LIMIT as usize);
        self.results = merged;
        // An empty batch that is not the last leaves the last query's rows in place.
        if self.results.is_empty() && !complete {
            return;
        }
        self.awaiting = false;
        self.rows = rows_of(&groups::ordered(&self.results));
        self.pointer.row = None;
        let retained = selected_id
            .filter(|_| self.keyboard_selection)
            .and_then(|id| self.rows.iter().position(|row| row.result.result_id == id));
        self.selected = retained.or((!self.rows.is_empty()).then_some(0));
        if !self.keyboard_selection {
            self.scroll = 0.0;
        }
        self.schedule_preload(now);
    }

    // ---- keys -------------------------------------------------------------------------------------------------------

    /// The field has a new caret, selection or focus.
    pub fn field_read(&mut self, reading: FieldReading) {
        self.field = reading;
    }

    /// A key of the field's (`TextInput.Keys.onPressed`). Returns whether the model took it; a key it does not take is the
    /// field's own.
    pub fn key(&mut self, key: Key, wire: &mut dyn Wire, now: Instant) -> bool {
        match key {
            Key::Menu => {
                if let Some(index) = self.selected {
                    self.open_app_menu(index, None);
                }
                true
            }
            Key::Escape => {
                self.escape(wire, now);
                true
            }
            Key::Left if self.preview_open => {
                self.preview_open = false;
                true
            }
            Key::Right if self.previewable().is_some() && self.field.at_end() => {
                self.preview_open = true;
                true
            }
            Key::SelectAll => {
                self.out.push(Out::Field(FieldAction::SelectAll));
                true
            }
            Key::Tab => {
                self.complete_name(wire, now);
                true
            }
            Key::Back | Key::Up => {
                self.move_selection(-1);
                true
            }
            Key::Down => {
                self.move_selection(1);
                true
            }
            Key::Return => {
                if self.selected.is_some_and(|row| row < self.rows.len()) {
                    if let Some(result) = self.selected_result().cloned() {
                        self.activate(result, None, now);
                    }
                    true
                } else if !self.failure.message().is_empty() && !self.text.is_empty() {
                    self.submit(wire, now);
                    true
                } else {
                    false
                }
            }
            Key::Left | Key::Right => false,
        }
    }

    /// `handleSearchEscape`: in command mode the text goes, otherwise the card.
    pub fn escape(&mut self, wire: &mut dyn Wire, now: Instant) {
        if self.command_mode() && !self.activating() {
            self.out
                .push(Out::Field(FieldAction::SetText(String::new())));
            self.text_changed("", wire, now);
            return;
        }
        self.close(wire, None);
    }

    /// `moveSelection`.
    pub fn move_selection(&mut self, delta: i64) {
        if self.rows.is_empty() {
            return;
        }
        self.keyboard_selection = true;
        let count = self.rows.len() as i64;
        let base = self.selected.map_or(0, |index| index as i64);
        self.selected = Some((base + delta).rem_euclid(count) as usize);
        let rows = self.row_layout();
        if let Some(index) = self.selected {
            self.scroll = rows.reveal(index, self.scroll, self.list_height());
        }
    }

    /// Puts the selected title in the field (`completeSelectedName`).
    fn complete_name(&mut self, wire: &mut dyn Wire, now: Instant) {
        if self.command_mode() || self.awaiting || self.activating() {
            return;
        }
        let Some(title) = self
            .selected_result()
            .map(|result| result.title.clone())
            .filter(|title| !title.is_empty())
        else {
            return;
        };
        self.out
            .push(Out::Field(FieldAction::SetText(title.clone())));
        self.text_changed(&title, wire, now);
    }

    /// Opens or closes the preview from the row's own control or the keys.
    pub fn toggle_preview(&mut self) {
        if self.previewable().is_some() {
            self.preview_open = !self.preview_open;
        }
    }

    /// Whether a chevron entrance is due for row `index`: once for each row that becomes selected since the card opened.
    pub fn claim_chevron(&mut self, index: usize) -> bool {
        if self.last_chevron == Some(index) {
            return false;
        }
        self.last_chevron = Some(index);
        true
    }

    // ---- activation -------------------------------------------------------------------------------------------------

    /// `activateResult`. The click `position`, if any, is where the launch effect starts.
    pub fn activate(&mut self, result: SearchResult, click: Option<(f64, f64)>, now: Instant) {
        if self.awaiting || self.activating() || result.result_id.is_empty() {
            return;
        }
        self.request = None;
        self.complete = true;
        self.failure = Failure::None;
        if result.provider_id == "applications"
            && result.kind == Kind::Application
            && let Some(id) = &result.desktop_id
        {
            self.out.push(Out::DockStart {
                id: id.clone(),
                name: result.title.clone(),
            });
        }
        self.launches += 1;
        let token = format!("search-{}", self.launches);
        self.out.push(Out::FeedbackBegin {
            token: token.clone(),
            name: result.title.clone(),
        });
        self.activation = Activation::Starting {
            token,
            launch: Launch {
                result,
                click,
                since: now,
            },
        };
    }

    /// The launch feedback answered: the daemon is asked to activate the result.
    pub fn feedback_begun(&mut self, token: &str, wire: &mut dyn Wire) {
        let Activation::Starting {
            token: current,
            launch,
        } = self.activation.clone()
        else {
            return;
        };
        if current != token {
            return;
        }
        match wire.activate(&launch.result.result_id) {
            Some(request) => self.activation = Activation::Waiting { request, launch },
            None => {
                self.out.push(Out::FeedbackEnd(current));
                self.end_dock(&launch.result);
                self.activation = Activation::Idle;
                self.failure = Failure::Row {
                    result_id: launch.result.result_id,
                    message: words::UNAVAILABLE.to_owned(),
                };
            }
        }
    }

    /// What the launch effect grows from: the icon of the row being launched, centred on the click or on the icon.
    fn launched(&self, launch: &Launch) -> Launched {
        let kind = row_kind(&launch.result);
        let web = kind == RowKind::Web;
        let featured = matches!(kind, RowKind::Calculation | RowKind::Weather);
        let edge = if web {
            20.0
        } else if kind == RowKind::Calculation {
            50.0
        } else if featured {
            46.0
        } else {
            34.0
        };
        let index = self
            .rows
            .iter()
            .position(|row| row.result.result_id == launch.result.result_id);
        let rows = self.row_layout();
        let (top, height) = index
            .and_then(|index| rows.boxes.get(index).copied())
            .unwrap_or((0.0, f64::from(kind.height())));
        let row = self.rows.get(index.unwrap_or(0));
        let header = row.is_some_and(|row| row.first_in_group);
        let row_top = top + if header { layout::HEADER } else { 0.0 };
        let row_height = f64::from(kind.height()).min(height);
        let icon_left = layout::PADDING + if web { 21.0 } else { 14.0 };
        let icon_centre = (
            icon_left + edge / 2.0,
            self.list_top(0.0) - self.scroll + row_top + row_height / 2.0,
        );
        Launched {
            result: launch.result.clone(),
            from: launch.click.unwrap_or(icon_centre),
            edge,
        }
    }

    // ---- the pointer ------------------------------------------------------------------------------------------------

    /// The rows do not hear the pointer while the card moves or the list scrolls (`pointerBlocked`).
    pub fn set_blocked(&mut self, blocked: bool) {
        if self.blocked == blocked {
            return;
        }
        self.blocked = blocked;
        self.pointer.row = None;
        self.pointer.last = None;
    }

    fn pointer_blocked(&self) -> bool {
        self.blocked || !self.is_open() || self.menu_open
    }

    /// The row at the card's own point `(x, y)`, if it is over the list.
    pub fn row_at(&self, point: (f64, f64), body_height: f64) -> Option<usize> {
        let top = self.list_top(body_height);
        let (x, y) = (point.0 - layout::PADDING, point.1 - top);
        let width = self.area.card_width() - layout::PADDING * 2.0;
        if x < 0.0 || x >= width || y < 0.0 || y >= self.list_height() {
            return None;
        }
        self.row_layout().at(y + self.scroll)
    }

    /// The pointer moved over the card (`resultPointer.selectAtPointer`): a row under it is selected, by real movement only.
    pub fn pointer_moved(&mut self, point: (f64, f64), body_height: f64) {
        let previous = self.pointer.last.replace(point);
        if self.pointer_blocked() || previous.is_none_or(|previous| previous == point) {
            return;
        }
        let row = self.row_at(point, body_height);
        self.pointer.row = row;
        if let Some(index) = row {
            self.keyboard_selection = false;
            self.selected = Some(index);
        }
    }

    /// The pointer left the card.
    pub fn pointer_left(&mut self) {
        self.pointer.last = None;
        self.pointer.row = None;
    }

    /// A click at the card's own point. Returns whether the model took it.
    pub fn clicked(
        &mut self,
        point: (f64, f64),
        secondary: bool,
        body_height: f64,
        now: Instant,
    ) -> bool {
        if self.pointer_blocked() {
            return false;
        }
        let Some(index) = self.row_at(point, body_height) else {
            return false;
        };
        // A row hears the mouse only once the pointer moved over it.
        if self.pointer.row != Some(index) || !self.rows_enabled() {
            return true;
        }
        let Some(result) = self.rows.get(index).map(|row| row.result.clone()) else {
            return true;
        };
        if secondary {
            self.open_app_menu(index, Some(point));
            return true;
        }
        let width = self.area.card_width() - layout::PADDING * 2.0;
        let in_preview = self.selected == Some(index)
            && self.can_preview(&result)
            && point.0 - layout::PADDING >= width - bingux_ui::desktop::PREVIEW_RESERVE as f64;
        if in_preview {
            self.preview_open = !self.preview_open;
        } else {
            self.activate(result, Some(point), now);
        }
        true
    }

    /// The wheel turned over the list: it scrolls by `notches` (positive down).
    pub fn wheel(&mut self, notches: f64) {
        if self.pointer_blocked() {
            return;
        }
        // The list is a plain `Flickable` in the QML (`SearchOverlay.qml:1334`), which sets no distance: the default one.
        self.scroll_to(self.scroll + WheelStep::default().units_for_notches(notches));
    }

    /// The row whose path line is under `point`, when it has a path line (`rowMouse.onWheel`: the point is in `subtitleViewport`).
    pub fn subtitle_at(&self, point: (f64, f64), body_height: f64) -> Option<usize> {
        let index = self.row_at(point, body_height)?;
        let row = self.rows.get(index)?;
        if row.kind != RowKind::Standard || row.result.subtitle.is_empty() {
            return None;
        }
        let rows = self.row_layout();
        let top = self.list_top(body_height) - self.scroll
            + rows.boxes.get(index).map_or(0.0, |each| each.0)
            + if row.first_in_group {
                layout::HEADER
            } else {
                0.0
            };
        let title =
            f64::from(DESK_TEXT_MEDIUM.line_at(DESK_TEXT_MEDIUM.size.px_in(SizeClass::Regular)));
        let path = f64::from(DESK_CAPTION.line_at(DESK_CAPTION.size.px_in(SizeClass::Regular)));
        let band_top =
            top + (f64::from(row.kind.height()) - (title + 2.0 + path)) / 2.0 + title + 2.0;
        (point.1 >= band_top && point.1 <= band_top + path).then_some(index)
    }

    /// Moves the path of row `index` by `delta` pixels, held between 0 and `overflow`.
    pub fn scroll_path(&mut self, index: usize, delta: f64, overflow: f64) {
        let Some(id) = self.rows.get(index).map(|row| row.result.result_id.clone()) else {
            return;
        };
        let held = match &self.path_scroll {
            Some((at, held_id, offset)) if *at == index && *held_id == id => *offset,
            _ => 0.0,
        };
        self.path_scroll = Some((index, id, (held + delta).clamp(0.0, overflow.max(0.0))));
    }

    /// How far the selected row's path is scrolled, when the wheel scrolled it. A path of a row that is no longer selected
    /// starts again from its beginning (the marquee resets when its row stops being active).
    pub fn path_offset(&mut self, index: usize) -> Option<f64> {
        let id = self
            .rows
            .get(index)
            .map(|row| row.result.result_id.as_str());
        match &self.path_scroll {
            Some((at, held_id, offset))
                if *at == index && Some(held_id.as_str()) == id && self.selected == Some(index) =>
            {
                Some(*offset)
            }
            Some(_) => {
                self.path_scroll = None;
                None
            }
            None => None,
        }
    }

    /// The scroll position, clamped to what there is.
    pub fn scroll_to(&mut self, offset: f64) {
        let rows = self.row_layout();
        self.scroll = offset.clamp(0.0, (rows.content - self.list_height()).max(0.0));
    }

    // ---- the application menu ---------------------------------------------------------------------------------------

    /// Asks for the menu of an application row (`openAppMenu`): `at` is a point of the card, or the row's own corner.
    pub fn open_app_menu(&mut self, index: usize, at: Option<(f64, f64)>) {
        let Some(result) = self.rows.get(index).map(|row| row.result.clone()) else {
            return;
        };
        if self.activating()
            || self.awaiting
            || result.desktop_id.is_none()
            || result.provider_id != "applications"
            || result.kind != Kind::Application
        {
            return;
        }
        let rows = self.row_layout();
        let row = rows.boxes.get(index).copied().unwrap_or((0.0, 0.0));
        let header = self.rows[index].first_in_group;
        let row_top =
            self.list_top(0.0) - self.scroll + row.0 + if header { layout::HEADER } else { 0.0 };
        let at = at.unwrap_or((
            layout::PADDING + 24.0,
            row_top + f64::from(self.rows[index].kind.height()),
        ));
        self.out.push(Out::AppMenu { result, at });
    }

    // ---- time -------------------------------------------------------------------------------------------------------

    /// Runs what is due at `now`: the launch timeout and the advance previews.
    pub fn tick(&mut self, wire: &mut dyn Wire, now: Instant) {
        if let Some(launch) = self.activation.launch()
            && self.is_open()
            && now >= launch.since + LAUNCH_TIMEOUT
        {
            let result = launch.result.clone();
            if let Activation::Waiting { request, .. } = &self.activation {
                wire.cancel(request);
            }
            self.end_launch();
            self.failure = Failure::Row {
                result_id: result.result_id,
                message: words::TIMED_OUT.to_owned(),
            };
        }
        if self.preload_due.is_some_and(|due| now >= due) {
            self.preload_due = None;
            let candidates = self.preload_candidates();
            self.out.push(Out::Preload(candidates));
        }
    }

    /// When the model next needs a turn by itself.
    pub fn next_due(&self) -> Option<Instant> {
        let timeout = self
            .activation
            .launch()
            .filter(|_| self.is_open())
            .map(|launch| launch.since + LAUNCH_TIMEOUT);
        [timeout, self.preload_due].into_iter().flatten().min()
    }

    /// What the model has asked for since the last call.
    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A daemon that records what it is asked and answers with ids it makes up.
    #[derive(Default)]
    struct Fake {
        queries: Vec<String>,
        activations: Vec<String>,
        cancelled: Vec<String>,
        refuse: bool,
    }

    impl Wire for Fake {
        fn query(&mut self, text: &str, _limit: u32) -> Option<String> {
            self.queries.push(text.to_owned());
            (!self.refuse).then(|| format!("q-{}", self.queries.len()))
        }

        fn activate(&mut self, result_id: &str) -> Option<String> {
            self.activations.push(result_id.to_owned());
            (!self.refuse).then(|| format!("a-{}", self.activations.len()))
        }

        fn cancel(&mut self, request_id: &str) {
            self.cancelled.push(request_id.to_owned());
        }
    }

    fn area() -> Area {
        Area {
            width: 1920.0,
            height: 1080.0,
            bar: 32.0,
            dock: 104.0,
        }
    }

    fn app(id: &str, title: &str, score: f64) -> SearchResult {
        SearchResult {
            result_id: id.to_owned(),
            desktop_id: Some(format!("{id}.desktop")),
            provider_id: "applications".to_owned(),
            kind: Kind::Application,
            title: title.to_owned(),
            subtitle: String::new(),
            icon: String::new(),
            score,
        }
    }

    fn file(id: &str, path: &str, score: f64) -> SearchResult {
        SearchResult {
            result_id: id.to_owned(),
            desktop_id: None,
            provider_id: "files".to_owned(),
            kind: Kind::File,
            title: path.rsplit('/').next().unwrap_or(path).to_owned(),
            subtitle: path.to_owned(),
            icon: String::new(),
            score,
        }
    }

    fn open(wire: &mut Fake) -> (Model, Instant) {
        let now = Instant::now();
        let mut model = Model::new(area(), true);
        model.connection_changed(Connection::Ready, wire, now);
        model.open(wire);
        model.take_out();
        (model, now)
    }

    fn typed(model: &mut Model, text: &str, wire: &mut Fake, now: Instant) -> String {
        model.text_changed(text, wire, now);
        format!("q-{}", wire.queries.len())
    }

    fn answer(
        model: &mut Model,
        request: &str,
        results: Vec<SearchResult>,
        complete: bool,
        wire: &mut Fake,
        now: Instant,
    ) {
        model.record(
            Record::Results {
                request_id: request.to_owned(),
                complete,
                results,
            },
            wire,
            now,
        );
    }

    #[test]
    fn opening_asks_for_the_keyboard_and_starts_empty() {
        let mut wire = Fake::default();
        let now = Instant::now();
        let mut model = Model::new(area(), true);
        model.connection_changed(Connection::Ready, &mut wire, now);
        model.open(&mut wire);
        assert!(model.is_open());
        assert_eq!(model.take_out(), vec![Out::Field(FieldAction::Focus)]);
        assert!(model.rows().is_empty());
        assert_eq!(model.body(), None, "nothing typed, nothing to say");
        assert_eq!(model.card_height(40.0), 64.0);
    }

    #[test]
    fn typing_sends_a_query_at_once_and_dims_the_old_rows_until_the_answer() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        assert_eq!(wire.queries, ["fi"]);
        assert!(model.awaiting);
        assert_eq!(model.status(), words::SEARCHING);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        assert_eq!(model.rows().len(), 1);
        assert_eq!(model.selected(), Some(0));
        assert!(model.rows_enabled());
        // The next key sends the next query and keeps the old row, dimmed.
        let second = typed(&mut model, "fil", &mut wire, now);
        assert_eq!(
            wire.cancelled,
            ["q-1"],
            "cancelling a finished request is harmless and the QML does it"
        );
        assert_eq!(model.rows().len(), 1, "the old rows stay");
        assert!(!model.rows_enabled(), "and are dimmed");
        answer(&mut model, &second, vec![], true, &mut wire, now);
        assert_eq!(model.body(), Some(Body::Empty));
    }

    #[test]
    fn a_new_query_cancels_the_one_still_running() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        typed(&mut model, "f", &mut wire, now);
        typed(&mut model, "fi", &mut wire, now);
        assert_eq!(wire.cancelled, ["q-1"]);
    }

    #[test]
    fn rows_merge_by_id_sort_by_score_and_group_in_order() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![
                file("f1", "/home/a/fi.txt", 0.5),
                app("firefox", "Firefox", 0.8),
            ],
            false,
            &mut wire,
            now,
        );
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.95), app("firefox", "Firefox", 0.8)],
            true,
            &mut wire,
            now,
        );
        let titles: Vec<&str> = model
            .rows()
            .iter()
            .map(|row| row.result.title.as_str())
            .collect();
        assert_eq!(titles, ["Files", "Firefox", "fi.txt"]);
        assert!(model.rows()[0].first_in_group);
        assert!(!model.rows()[1].first_in_group);
        assert!(model.rows()[2].first_in_group);
        assert_eq!(model.row_heights(), vec![74.0, 50.0, 74.0]);
    }

    #[test]
    fn an_empty_batch_that_is_not_the_last_keeps_the_old_rows() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let first = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &first,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        let second = typed(&mut model, "fil", &mut wire, now);
        answer(&mut model, &second, vec![], false, &mut wire, now);
        assert_eq!(model.rows().len(), 1);
        assert!(model.awaiting, "still waiting");
        answer(&mut model, &second, vec![], true, &mut wire, now);
        assert!(model.rows().is_empty());
    }

    #[test]
    fn answers_to_other_requests_and_after_completion_are_ignored() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            "q-99",
            vec![app("a", "A", 0.5)],
            true,
            &mut wire,
            now,
        );
        assert!(model.rows().is_empty());
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.5)],
            true,
            &mut wire,
            now,
        );
        answer(
            &mut model,
            &request,
            vec![app("b", "B", 0.5)],
            true,
            &mut wire,
            now,
        );
        assert_eq!(model.rows().len(), 1);
    }

    #[test]
    fn at_most_twenty_rows_are_kept() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        let many = (0..30)
            .map(|index| app(&format!("a{index}"), &format!("App {index:02}"), 0.5))
            .collect();
        answer(&mut model, &request, many, true, &mut wire, now);
        assert_eq!(model.rows().len(), 20);
    }

    #[test]
    fn arrows_wrap_and_the_selection_is_kept_by_id_while_more_rows_arrive() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.9), app("b", "B", 0.8), app("c", "C", 0.7)],
            false,
            &mut wire,
            now,
        );
        model.key(Key::Up, &mut wire, now);
        assert_eq!(
            model.selected(),
            Some(2),
            "up from the first wraps to the last"
        );
        model.key(Key::Down, &mut wire, now);
        assert_eq!(model.selected(), Some(0));
        model.key(Key::Down, &mut wire, now);
        assert_eq!(
            model.selected_result().map(|r| r.result_id.as_str()),
            Some("b")
        );
        // A better row arrives in the next batch of the same query: the chosen row stays chosen.
        answer(
            &mut model,
            &request,
            vec![app("z", "Z", 0.95)],
            true,
            &mut wire,
            now,
        );
        assert_eq!(
            model.selected_result().map(|r| r.result_id.as_str()),
            Some("b")
        );
        assert_eq!(model.selected(), Some(2));
    }

    #[test]
    fn a_new_query_starts_on_the_first_row_again() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.9), app("b", "B", 0.8)],
            true,
            &mut wire,
            now,
        );
        model.key(Key::Down, &mut wire, now);
        assert_eq!(model.selected(), Some(1));
        let next = typed(&mut model, "ab", &mut wire, now);
        assert_eq!(model.selected(), Some(0));
        answer(
            &mut model,
            &next,
            vec![app("b", "B", 0.8), app("z", "Z", 0.9)],
            true,
            &mut wire,
            now,
        );
        assert_eq!(model.selected(), Some(0));
    }

    #[test]
    fn tab_puts_the_selected_title_in_the_field_and_asks_for_it() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        assert_eq!(model.hint(), "les");
        assert!(model.key(Key::Tab, &mut wire, now));
        assert!(
            model
                .take_out()
                .contains(&Out::Field(FieldAction::SetText("Files".to_owned())))
        );
        assert_eq!(model.text(), "Files");
        assert_eq!(wire.queries.last().map(String::as_str), Some("Files"));
    }

    #[test]
    fn a_title_that_does_not_start_with_the_text_is_hinted_after_a_dot() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "browser", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("ff", "Firefox", 0.9)],
            true,
            &mut wire,
            now,
        );
        assert_eq!(model.hint(), "  ·  Firefox");
    }

    #[test]
    fn command_mode_clears_the_text_on_escape_and_closes_on_the_next() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        typed(&mut model, ">ls", &mut wire, now);
        assert!(model.command_mode());
        model.key(Key::Escape, &mut wire, now);
        assert!(model.is_open());
        assert!(
            model
                .take_out()
                .contains(&Out::Field(FieldAction::SetText(String::new())))
        );
        model.text_changed("", &mut wire, now);
        model.key(Key::Escape, &mut wire, now);
        assert!(!model.is_open());
    }

    #[test]
    fn blank_and_unsendable_text_fails_before_the_daemon_hears_of_it() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        typed(&mut model, "   ", &mut wire, now);
        assert!(wire.queries.is_empty());
        assert_eq!(model.failure().message(), words::ENTER_TEXT);
        assert_eq!(model.body(), Some(Body::Error));
        typed(&mut model, "a\u{7}", &mut wire, now);
        assert_eq!(model.failure().message(), words::INVALID_TEXT);
    }

    #[test]
    fn a_daemon_that_is_away_shows_the_offline_message_and_a_reconnect_asks_again() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        model.connection_changed(Connection::Connecting, &mut wire, now);
        assert!(model.rows().is_empty());
        assert_eq!(model.body(), Some(Body::Offline));
        assert_eq!(model.status(), "");
        model.connection_changed(Connection::Ready, &mut wire, now);
        assert_eq!(wire.queries, ["fi", "fi"], "the text goes again");
    }

    #[test]
    fn a_failed_query_with_rows_is_a_partial_warning_and_with_none_an_error() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            false,
            &mut wire,
            now,
        );
        model.record(
            Record::Error {
                request_id: request.clone(),
                code: Code::ProviderFailed,
            },
            &mut wire,
            now,
        );
        assert_eq!(model.body(), Some(Body::Partial));
        assert_eq!(model.rows().len(), 1);
        let second = typed(&mut model, "fil", &mut wire, now);
        model.record(
            Record::Error {
                request_id: second,
                code: Code::Unavailable,
            },
            &mut wire,
            now,
        );
        assert_eq!(model.body(), Some(Body::Error));
        assert_eq!(model.failure().message(), words::UNAVAILABLE);
    }

    #[test]
    fn return_with_an_error_and_no_rows_asks_again() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        model.record(
            Record::Error {
                request_id: request,
                code: Code::InvalidRequest,
            },
            &mut wire,
            now,
        );
        assert!(model.key(Key::Return, &mut wire, now));
        assert_eq!(wire.queries.len(), 2);
    }

    #[test]
    fn activating_begins_the_launch_feedback_then_asks_the_daemon_then_closes_on_its_word() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        model.take_out();
        assert!(model.key(Key::Return, &mut wire, now));
        let out = model.take_out();
        let token = out
            .iter()
            .find_map(|out| match out {
                Out::FeedbackBegin { token, .. } => Some(token.clone()),
                _ => None,
            })
            .expect("the feedback begins first");
        assert!(out.contains(&Out::DockStart {
            id: "files.desktop".to_owned(),
            name: "Files".to_owned()
        }));
        assert!(
            wire.activations.is_empty(),
            "the daemon waits for the feedback"
        );
        assert_eq!(model.status(), words::OPENING);
        assert!(model.read_only());
        model.feedback_begun(&token, &mut wire);
        assert_eq!(wire.activations, ["files"]);
        model.record(
            Record::Activated {
                request_id: "a-1".to_owned(),
            },
            &mut wire,
            now,
        );
        assert!(!model.is_open());
        let closed = model.take_out();
        assert!(matches!(
            closed.last(),
            Some(Out::Close { launched: Some(launched) }) if launched.result.result_id == "files"
        ));
        assert!(
            !closed
                .iter()
                .any(|out| matches!(out, Out::FeedbackEnd(_) | Out::DockEnd(_))),
            "the launch goes on after the card closes"
        );
    }

    #[test]
    fn an_activation_that_fails_puts_its_message_on_the_row_and_ends_the_launch() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        model.key(Key::Return, &mut wire, now);
        let token = model
            .take_out()
            .into_iter()
            .find_map(|out| match out {
                Out::FeedbackBegin { token, .. } => Some(token),
                _ => None,
            })
            .expect("feedback");
        model.feedback_begun(&token, &mut wire);
        model.record(
            Record::Error {
                request_id: "a-1".to_owned(),
                code: Code::UnknownResult,
            },
            &mut wire,
            now,
        );
        assert_eq!(
            model.row_failure(),
            Some(("files", words::error_message(Code::UnknownResult)))
        );
        assert!(
            model
                .take_out()
                .contains(&Out::DockEnd("files.desktop".to_owned()))
        );
        assert!(!model.activating());
        assert_eq!(model.row_heights(), vec![74.0 + 28.0]);
        assert_eq!(model.body(), None, "a row's failure is shown on the row");
    }

    #[test]
    fn a_command_that_fails_says_which() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, ">ls", &mut wire, now);
        let command = SearchResult {
            result_id: "cmd".to_owned(),
            desktop_id: None,
            provider_id: "command".to_owned(),
            kind: Kind::Command,
            title: "ls".to_owned(),
            subtitle: "Run command".to_owned(),
            icon: String::new(),
            score: 1.0,
        };
        answer(&mut model, &request, vec![command], true, &mut wire, now);
        model.key(Key::Return, &mut wire, now);
        let token = model
            .take_out()
            .into_iter()
            .find_map(|out| match out {
                Out::FeedbackBegin { token, .. } => Some(token),
                _ => None,
            })
            .expect("feedback");
        model.feedback_begun(&token, &mut wire);
        model.record(
            Record::Error {
                request_id: "a-1".to_owned(),
                code: Code::ProviderFailed,
            },
            &mut wire,
            now,
        );
        assert_eq!(
            model.row_failure().map(|(_, message)| message),
            Some("Could not run ls.")
        );
    }

    #[test]
    fn an_activation_that_takes_three_seconds_times_out_and_cancels() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        model.key(Key::Return, &mut wire, now);
        let token = model
            .take_out()
            .into_iter()
            .find_map(|out| match out {
                Out::FeedbackBegin { token, .. } => Some(token),
                _ => None,
            })
            .expect("feedback");
        model.feedback_begun(&token, &mut wire);
        model.tick(&mut wire, now + PRELOAD_DELAY);
        assert_eq!(model.next_due(), Some(now + LAUNCH_TIMEOUT));
        model.tick(&mut wire, now + LAUNCH_TIMEOUT - Duration::from_millis(1));
        assert!(model.activating());
        model.tick(&mut wire, now + LAUNCH_TIMEOUT);
        assert!(!model.activating());
        assert_eq!(
            model.row_failure().map(|(_, message)| message),
            Some(words::TIMED_OUT)
        );
        assert_eq!(wire.cancelled, ["a-1"]);
    }

    #[test]
    fn the_preview_opens_with_right_at_the_end_of_a_file_and_closes_with_left() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "notes", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![file("f", "/home/a/notes.txt", 0.9)],
            true,
            &mut wire,
            now,
        );
        // The caret is in the middle: Right is the field's.
        model.field_read(FieldReading {
            focused: true,
            caret: Some(2),
            chars: 5,
            selecting: false,
        });
        assert!(!model.key(Key::Right, &mut wire, now));
        model.field_read(FieldReading {
            focused: true,
            caret: Some(5),
            chars: 5,
            selecting: false,
        });
        assert!(model.key(Key::Right, &mut wire, now));
        assert!(model.preview_open());
        assert!(model.key(Key::Left, &mut wire, now));
        assert!(!model.preview_open());
        assert!(
            !model.key(Key::Left, &mut wire, now),
            "Left moves the caret again"
        );
    }

    #[test]
    fn only_files_with_a_known_extension_at_an_absolute_path_have_a_preview() {
        let model = Model::new(area(), true);
        assert!(model.can_preview(&file("a", "/x/doc.PDF", 0.5)));
        assert!(!model.can_preview(&file("a", "/x/archive.rar", 0.5)));
        assert!(!model.can_preview(&file("a", "relative.txt", 0.5)));
        assert!(!model.can_preview(&app("a", "A", 0.5)));
        let off = Model::new(area(), false);
        assert!(!off.can_preview(&file("a", "/x/doc.pdf", 0.5)));
    }

    #[test]
    fn nearby_previews_are_asked_for_160_ms_after_the_rows_change() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "doc", &mut wire, now);
        let files = (0..9)
            .map(|index| {
                file(
                    &format!("f{index}"),
                    &format!("/x/doc{index}.txt"),
                    0.9 - f64::from(index) * 0.01,
                )
            })
            .collect();
        answer(&mut model, &request, files, true, &mut wire, now);
        assert_eq!(model.next_due(), Some(now + PRELOAD_DELAY));
        model.tick(&mut wire, now + PRELOAD_DELAY);
        let Some(Out::Preload(paths)) = model.take_out().into_iter().last() else {
            panic!("a preload");
        };
        assert_eq!(paths.len(), 6);
        assert_eq!(paths[0], "/x/doc0.txt");
    }

    #[test]
    fn the_pointer_selects_only_on_movement_and_clicks_only_a_row_it_moved_over() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.9), app("b", "B", 0.8), app("c", "C", 0.7)],
            true,
            &mut wire,
            now,
        );
        // Rows: the list starts at 6 + 52 + 4 = 62; the first has a header (24 px).
        let (x, first, second) = (100.0, 62.0 + 24.0 + 10.0, 62.0 + 74.0 + 2.0 + 10.0);
        // The pointer was never seen: the first position only records itself.
        model.pointer_moved((x, first), 0.0);
        assert_eq!(model.selected(), Some(0));
        assert!(
            model.clicked((x, second), false, 0.0, now),
            "taken, but not acted on"
        );
        assert!(wire.activations.is_empty());
        model.pointer_moved((x, second), 0.0);
        assert_eq!(model.selected(), Some(1));
        model.pointer_moved((x, second), 0.0);
        model.clicked((x, second), false, 0.0, now);
        assert!(
            matches!(model.activation(), Activation::Starting { launch, .. } if launch.result.result_id == "b")
        );
        assert_eq!(
            match model.activation() {
                Activation::Starting { launch, .. } => launch.click,
                _ => None,
            },
            Some((x, second))
        );
    }

    #[test]
    fn a_blocked_card_ignores_the_pointer() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.9), app("b", "B", 0.8)],
            true,
            &mut wire,
            now,
        );
        model.set_blocked(true);
        model.pointer_moved((100.0, 90.0), 0.0);
        model.pointer_moved((100.0, 170.0), 0.0);
        assert_eq!(model.selected(), Some(0));
        model.set_blocked(false);
        model.pointer_moved((100.0, 175.0), 0.0);
        assert_eq!(
            model.selected(),
            Some(0),
            "the first position after a block only records itself"
        );
    }

    #[test]
    fn the_card_grows_with_its_rows_up_to_the_list_s_cap() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        let many = (0..12)
            .map(|index| {
                app(
                    &format!("a{index}"),
                    &format!("App {index:02}"),
                    0.9 - f64::from(index) * 0.01,
                )
            })
            .collect();
        answer(&mut model, &request, many, true, &mut wire, now);
        assert_eq!(model.list_height(), 420.0);
        assert_eq!(model.card_height(0.0), 6.0 + 52.0 + 4.0 + 420.0 + 6.0);
        model.move_selection(-1);
        assert_eq!(model.selected(), Some(11));
        assert_eq!(
            model.scroll(),
            model.row_layout().content - 420.0,
            "the list scrolled to the last row"
        );
    }

    #[test]
    fn a_connection_that_drops_ends_a_launch_in_flight() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "fi", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("files", "Files", 0.9)],
            true,
            &mut wire,
            now,
        );
        model.key(Key::Return, &mut wire, now);
        model.take_out();
        model.connection_changed(Connection::Connecting, &mut wire, now);
        let out = model.take_out();
        assert!(out.iter().any(|out| matches!(out, Out::FeedbackEnd(_))));
        assert!(out.contains(&Out::DockEnd("files.desktop".to_owned())));
        assert!(!model.activating());
    }

    #[test]
    fn closing_cancels_the_request_and_forgets_everything() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        typed(&mut model, "fi", &mut wire, now);
        model.close(&mut wire, None);
        assert_eq!(wire.cancelled, ["q-1"]);
        assert_eq!(model.text(), "");
        assert!(model.take_out().contains(&Out::Close { launched: None }));
        model.open(&mut wire);
        assert!(model.rows().is_empty());
    }

    #[test]
    fn the_chevron_enters_once_for_each_row_that_becomes_selected() {
        let mut wire = Fake::default();
        let (mut model, _) = open(&mut wire);
        assert!(model.claim_chevron(0));
        assert!(
            !model.claim_chevron(0),
            "typing rebuilds the rows without a new entrance"
        );
        assert!(model.claim_chevron(1));
        assert!(model.claim_chevron(0));
    }
    #[test]
    fn the_wheel_over_a_path_scrolls_it_sideways_and_stops_at_its_ends() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "re", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![file(
                "report",
                "/home/someone/documents/a/very/long/folder/report.txt",
                0.9,
            )],
            true,
            &mut wire,
            now,
        );
        // The first row: the card's inset, the field, the gap and the group header, then half the row less the two lines.
        let row_top = layout::PADDING + 52.0 + layout::COLUMN_GAP + layout::HEADER;
        let on_path = (100.0, row_top + 35.0);
        assert_eq!(model.subtitle_at(on_path, 0.0), Some(0));
        assert_eq!(
            model.subtitle_at((100.0, row_top + 8.0), 0.0),
            None,
            "the title line is not the path"
        );
        model.scroll_path(0, 40.0, 100.0);
        assert_eq!(model.path_offset(0), Some(40.0));
        model.scroll_path(0, 80.0, 100.0);
        assert_eq!(model.path_offset(0), Some(100.0), "held at the overflow");
        model.scroll_path(0, -500.0, 100.0);
        assert_eq!(model.path_offset(0), Some(0.0), "held at the start");
    }

    #[test]
    fn the_menu_key_and_a_right_click_ask_for_the_menu_of_an_application_row_and_of_no_other() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.9), file("f", "/home/someone/a.txt", 0.5)],
            true,
            &mut wire,
            now,
        );
        model.take_out();
        // The menu key opens the selected row's menu at the row's own corner: 24 px in, at the row's bottom edge.
        assert!(model.key(Key::Menu, &mut wire, now));
        let list_top = layout::PADDING + 52.0 + layout::COLUMN_GAP;
        match model.take_out().as_slice() {
            [Out::AppMenu { result, at }] => {
                assert_eq!(result.result_id, "a");
                assert_eq!(
                    *at,
                    (layout::PADDING + 24.0, list_top + layout::HEADER + 50.0)
                );
            }
            other => panic!("one menu was asked for, got {other:?}"),
        }
        // A right click opens it where the pointer is, once the pointer has moved over the row.
        let on_app = (100.0, list_top + layout::HEADER + 10.0);
        model.pointer_moved((50.0, 5.0), 0.0);
        model.pointer_moved(on_app, 0.0);
        assert!(model.clicked(on_app, true, 0.0, now));
        match model.take_out().as_slice() {
            [Out::AppMenu { result, at }] => {
                assert_eq!(result.result_id, "a");
                assert_eq!(*at, on_app);
            }
            other => panic!("one menu was asked for, got {other:?}"),
        }
        // A file has no menu, by key or by click.
        model.move_selection(1);
        assert_eq!(model.selected(), Some(1));
        assert!(model.key(Key::Menu, &mut wire, now));
        let on_file = (100.0, list_top + 74.0 + 2.0 + layout::HEADER + 10.0);
        model.pointer_moved(on_file, 0.0);
        model.clicked(on_file, true, 0.0, now);
        assert_eq!(model.take_out(), Vec::new(), "a file asks for no menu");
    }

    #[test]
    fn with_the_menu_up_the_card_ignores_the_pointer_and_closing_takes_the_menu_with_it() {
        let mut wire = Fake::default();
        let (mut model, now) = open(&mut wire);
        let request = typed(&mut model, "a", &mut wire, now);
        answer(
            &mut model,
            &request,
            vec![app("a", "A", 0.9), app("b", "B", 0.8)],
            true,
            &mut wire,
            now,
        );
        model.set_menu_open(true);
        assert!(model.menu_open());
        let on_row = (100.0, 62.0 + 24.0 + 10.0);
        model.pointer_moved(on_row, 0.0);
        assert!(
            !model.clicked(on_row, false, 0.0, now),
            "the menu has the pointer"
        );
        assert!(wire.activations.is_empty());
        model.close(&mut wire, None);
        assert!(!model.menu_open(), "a closed card has no menu");
    }
}
