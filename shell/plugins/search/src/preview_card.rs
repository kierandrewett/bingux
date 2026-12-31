//! The file in the preview pane: asking the worker for it, what came back, and the pane's own state (`SearchPreview.qml`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use bingux_shell_host::LateWaker;
use bingux_ui::desktop::{DbView, PaneAction, PaneBody, PaneFact, PanePage, PaneView, RowIcon};

use crate::preview::{
    Details, FileKind, TableData, Worker, details_of, file_size, helper_command, image_bytes,
    table_of,
};

/// How many pages are rasterised before the pane has said how big its viewport is: the first ones, which it shows.
const PAGES_UNTIL_SIZED: usize = 4;
/// The gap between pages, and the room round them in the viewport (`SearchPreview.qml:262`, `anchors.margins`).
const PAGE_GAP: f64 = 12.0;
const PAGE_MARGIN: f64 = 8.0;
/// How long the pane fades out before it shows the next file (`Theme.previewCloseMotion`).
pub const SWITCH: Duration = Duration::from_millis(150);
/// The width of the pane's viewport at its full size: the card, its margin and the viewport's own.
const VIEWPORT_WIDTH: f64 = 500.0 - 2.0 - 16.0;
/// The zoom limits and steps (`SearchPreview.qml:200`, `:455`, `:479`, `:63`).
const ZOOM_MIN: f64 = 0.5;
const ZOOM_MAX: f64 = 4.0;
const ZOOM_BUTTON: f64 = 1.25;

/// What the pane draws, as plain data: the tree builds a [`bingux_ui::desktop::PreviewPane`] from it.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneData {
    pub icon: RowIcon,
    pub title: String,
    pub summary: String,
    pub body: PaneBody,
    pub light: bool,
    pub zoom: f32,
    pub label: String,
    pub facts: Vec<PaneFact>,
    pub information_open: bool,
    pub controls_enabled: bool,
    /// The file's path, which tells the pane a new file began.
    pub file: String,
    /// The file is being swapped for another: the pane is fading out.
    pub switching: bool,
    /// The size of the output the pane is on, which the table chooser's menu is kept inside.
    pub output: (f32, f32),
}

impl Default for PaneData {
    fn default() -> Self {
        Self {
            icon: RowIcon::Symbolic("text-x-generic-symbolic".to_owned()),
            title: String::new(),
            summary: String::new(),
            body: PaneBody::Loading,
            light: false,
            zoom: 1.0,
            label: String::new(),
            facts: Vec::new(),
            information_open: true,
            controls_enabled: false,
            file: String::new(),
            switching: false,
            output: (0.0, 0.0),
        }
    }
}

/// One page's raster: asked for, or made.
#[derive(Debug, Default)]
struct Slot {
    request: Option<u64>,
    image: Option<Arc<Vec<u8>>>,
    error: Option<String>,
    /// The width it was asked for at, in pixels.
    asked: u32,
}

/// The table of a database file that the pane shows.
struct Table {
    data: TableData,
    request: Option<u64>,
    error: String,
}

/// The file in the pane.
struct Shown {
    table: Option<Table>,
    path: String,
    title: String,
    info: Option<u64>,
    details: Option<Result<Details, String>>,
    slots: Vec<Slot>,
}

/// The pane's state and the worker behind it.
pub struct Controller {
    worker: Worker,
    shown: Option<Shown>,
    zoom: f64,
    light: bool,
    information_open: bool,
    /// How the viewport is scrolled, as the pane last said.
    view: PaneView,
    /// The file that is wanted next, and when the pane has faded out and shows it.
    leaving: Option<(Instant, Option<(String, String)>)>,
}

/// A date as `21 Dec 2026, 10:00` in the person's time zone.
pub fn date_text(seconds: f64) -> String {
    jiff::Timestamp::from_second(seconds as i64)
        .map(|stamp| {
            stamp
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d %b %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

impl Controller {
    /// A pane with no file, over the preview worker (`helper_command`).
    pub fn new(waker: LateWaker) -> Self {
        Self::with_command(Some(helper_command()), waker)
    }

    /// A pane with no file, over the worker `command` starts; with none every request fails at once.
    pub fn with_command(command: Option<Vec<String>>, waker: LateWaker) -> Self {
        Self {
            worker: Worker::start(command, waker),
            shown: None,
            zoom: 1.0,
            light: false,
            information_open: true,
            view: PaneView::default(),
            leaving: None,
        }
    }

    /// Prepares these files in advance.
    pub fn preload(&self, paths: Vec<String>) {
        self.worker.preload(paths);
    }

    /// The file whose preview is wanted, or none. A file that replaces one that is on show waits for the pane to fade out
    /// (`SearchPreview.qml:23-41`): [`pump`](Self::pump) shows it when the 150 ms are over.
    pub fn show(&mut self, wanted: Option<(String, String)>) {
        let same = match (&self.shown, &wanted) {
            (Some(shown), Some((path, _))) => shown.path == *path,
            (None, None) => true,
            _ => false,
        };
        if same {
            self.leaving = None;
            return;
        }
        let replaces = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.details.is_some())
            && wanted.is_some();
        if replaces {
            let pending = self.leaving.as_ref().and_then(|(_, next)| next.as_ref());
            if pending != wanted.as_ref() {
                self.leaving = Some((Instant::now() + SWITCH, wanted));
            }
            return;
        }
        self.leaving = None;
        self.begin(wanted);
    }

    /// Starts on `wanted` now.
    fn begin(&mut self, wanted: Option<(String, String)>) {
        if let Some(old) = self.shown.take() {
            self.cancel(&old);
        }
        self.zoom = 1.0;
        self.view = PaneView::default();
        if let Some((path, title)) = wanted {
            let info = self.worker.request(vec!["info".to_owned(), path.clone()]);
            self.shown = Some(Shown {
                path,
                title,
                info: Some(info),
                details: None,
                slots: Vec::new(),
                table: None,
            });
        }
    }

    /// When the pane next needs a turn of its own: the end of a fade.
    pub fn next_due(&self) -> Option<Instant> {
        self.leaving.as_ref().map(|(due, _)| *due)
    }

    /// The pane scrolled or changed size: the pages that come into view are asked for.
    pub fn set_view(&mut self, view: PaneView) {
        if view != self.view {
            self.view = view;
            self.request_pages();
        }
    }

    fn cancel(&self, shown: &Shown) {
        if let Some(info) = shown.info {
            self.worker.cancel(info);
        }
        for slot in &shown.slots {
            if let Some(request) = slot.request {
                self.worker.cancel(request);
            }
        }
    }

    pub fn is_showing(&self) -> bool {
        self.shown.is_some()
    }

    /// The width a page is drawn at, in logical pixels, at `zoom`.
    fn page_width(zoom: f64, details: &Details, index: usize) -> f64 {
        match (details.kind, details.pages.get(index)) {
            (FileKind::Image | FileKind::Animation, Some(size)) if size.height > 0.0 => {
                VIEWPORT_WIDTH.min(300.0 * size.width / size.height) * zoom
            }
            _ => VIEWPORT_WIDTH * zoom,
        }
    }

    /// Where each page is in the scrolled content: its top and height, in logical pixels (`SearchPreview.qml:262-300`).
    fn page_boxes(zoom: f64, details: &Details) -> Vec<(f64, f64)> {
        let mut top = PAGE_MARGIN;
        details
            .pages
            .iter()
            .enumerate()
            .map(|(index, size)| {
                let width = Self::page_width(zoom, details, index);
                let height = if size.width > 0.0 {
                    width * size.height / size.width
                } else {
                    width
                };
                let place = (top, height);
                top += height + PAGE_GAP;
                place
            })
            .collect()
    }

    /// Asks for the pages that are within a viewport above and two below the visible part (`DocumentPreviewRequest.active`), at
    /// the width they are drawn at, twice over. Before the pane has said how big it is, the first few.
    fn request_pages(&mut self) {
        let Self {
            worker,
            shown,
            zoom,
            view,
            ..
        } = self;
        let Some(shown) = shown.as_mut() else {
            return;
        };
        let Some(Ok(details)) = shown.details.as_ref() else {
            return;
        };
        let boxes = Self::page_boxes(*zoom, details);
        for (index, (top, height)) in boxes.iter().enumerate() {
            let wanted = if view.height > 0.0 {
                let scrolled = f64::from(view.y);
                let port = f64::from(view.height);
                top + height >= scrolled - port && *top <= scrolled + port * 2.0
            } else {
                index < PAGES_UNTIL_SIZED
            };
            if !wanted {
                continue;
            }
            let width = (Self::page_width(*zoom, details, index) * 2.0).ceil() as u32;
            let slot = &mut shown.slots[index];
            if slot.asked == width && (slot.image.is_some() || slot.request.is_some()) {
                continue;
            }
            if let Some(old) = slot.request.take() {
                worker.cancel(old);
            }
            slot.asked = width;
            slot.request = Some(worker.request(vec![
                "page".to_owned(),
                shown.path.clone(),
                index.to_string(),
                width.to_string(),
            ]));
        }
    }

    /// The page at the middle of the viewport, which the toolbar names (`pages.indexAt(...)`: a point in a gap is none, so the
    /// first page).
    fn page_in_view(&self, details: &Details) -> usize {
        let middle = f64::from(self.view.y) + f64::from(self.view.height) / 2.0 - PAGE_MARGIN;
        let mut top = 0.0;
        for (index, (_, height)) in Self::page_boxes(self.zoom, details).iter().enumerate() {
            if middle >= top && middle < top + height {
                return index;
            }
            top += height + PAGE_GAP;
        }
        0
    }

    /// Takes what the worker answered. Returns whether the pane has something new to draw.
    pub fn pump(&mut self) -> bool {
        let answers = self.worker.take();
        let mut changed = false;
        if let Some((due, _)) = &self.leaving
            && Instant::now() >= *due
            && let Some((_, next)) = self.leaving.take()
        {
            self.begin(next);
            changed = true;
        }
        for (id, data) in answers {
            let Some(shown) = self.shown.as_mut() else {
                continue;
            };
            if shown.info == Some(id) {
                shown.info = None;
                let details = details_of(&data);
                if let Ok(details) = &details {
                    shown.slots = details.pages.iter().map(|_| Slot::default()).collect();
                    shown.table = details.table.clone().map(|data| Table {
                        data,
                        request: None,
                        error: String::new(),
                    });
                }
                shown.details = Some(details);
                self.request_pages();
                changed = true;
            } else if let Some(table) = shown
                .table
                .as_mut()
                .filter(|table| table.request == Some(id))
            {
                table.request = None;
                match table_of(&data) {
                    Ok(next) => {
                        table.data = next;
                        table.error.clear();
                    }
                    Err(error) => table.error = error,
                }
                changed = true;
            } else if let Some(slot) = shown.slots.iter_mut().find(|slot| slot.request == Some(id))
            {
                slot.request = None;
                if let Some(error) = data.get("error").and_then(|error| error.as_str()) {
                    slot.error = Some(error.to_owned());
                } else if let Some(bytes) = data
                    .get("image")
                    .and_then(|image| image.as_str())
                    .and_then(image_bytes)
                {
                    slot.image = Some(Arc::new(bytes));
                    slot.error = None;
                }
                changed = true;
            }
        }
        changed
    }

    /// What a press on the pane's controls does.
    pub fn act(&mut self, action: PaneAction) {
        match action {
            PaneAction::Table(index) => {
                let name = self
                    .shown
                    .as_ref()
                    .and_then(|shown| shown.table.as_ref())
                    .and_then(|table| table.data.tables.get(index).cloned());
                if let Some(name) = name {
                    self.load_table(name, 0);
                }
            }
            PaneAction::PreviousRows => self.page_table(-100),
            PaneAction::NextRows => self.page_table(100),
            PaneAction::Background => self.light = !self.light,
            PaneAction::ZoomOut => self.set_zoom(self.zoom / ZOOM_BUTTON),
            PaneAction::ZoomIn => self.set_zoom(self.zoom * ZOOM_BUTTON),
            PaneAction::ZoomReset | PaneAction::Fit => self.set_zoom(1.0),
            PaneAction::Information => self.information_open = !self.information_open,
        }
    }

    /// Reads another 100 rows of the table that is shown (`PreviewDatabase.load`).
    fn page_table(&mut self, by: i64) {
        let Some((name, offset)) = self
            .shown
            .as_ref()
            .and_then(|shown| shown.table.as_ref())
            .filter(|table| table.request.is_none())
            .map(|table| (table.data.table.clone(), table.data.offset))
        else {
            return;
        };
        let target = (offset as i64 + by).max(0) as usize;
        self.load_table(name, target);
    }

    fn load_table(&mut self, name: String, offset: usize) {
        let Self { worker, shown, .. } = self;
        let Some(shown) = shown.as_mut() else {
            return;
        };
        let path = shown.path.clone();
        let Some(table) = shown.table.as_mut() else {
            return;
        };
        if let Some(old) = table.request.take() {
            worker.cancel(old);
        }
        table.request =
            Some(worker.request(vec!["table".to_owned(), path, name, offset.to_string()]));
    }

    /// Zooms by `steps` notches of the wheel, 1.1 for each (`zoomBy`).
    pub fn zoom_by(&mut self, steps: f64) {
        self.set_zoom(self.zoom * 1.1_f64.powf(steps));
    }

    pub fn reset_zoom(&mut self) {
        self.set_zoom(1.0);
    }

    fn set_zoom(&mut self, zoom: f64) {
        if self
            .shown
            .as_ref()
            .is_none_or(|shown| shown.details.is_none())
        {
            return;
        }
        self.zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        self.request_pages();
    }

    /// The facts of a file, in the order the QML lists them (`SearchPreview.qml:112-194`).
    fn facts(&self, shown: &Shown, details: &Details) -> Vec<PaneFact> {
        let fact = |label: &str, value: String| PaneFact {
            label: label.to_owned(),
            value,
            middle: false,
        };
        let mut rows = Vec::new();
        if let Some(created) = details.created {
            rows.push(fact("Created", date_text(created)));
        }
        rows.push(fact("Modified", date_text(details.modified)));
        if let Some(content) = details.content_created {
            rows.push(fact("Content created", date_text(content)));
        }
        match (details.kind, details.pages.first()) {
            (FileKind::Image | FileKind::Animation, Some(size)) => rows.push(fact(
                "Dimensions",
                format!("{} × {}", size.width as u64, size.height as u64),
            )),
            (FileKind::Pdf, _) => rows.push(fact("Pages", details.pages.len().to_string())),
            _ => {}
        }
        if let Some(duration) = details.duration {
            rows.push(fact(
                "Duration",
                format!(
                    "{}:{:02}",
                    (duration / 60.0).floor() as u64,
                    (duration % 60.0).floor() as u64
                ),
            ));
        }
        if let Some((width, height)) = details.dimensions {
            rows.push(fact("Dimensions", format!("{width} × {height}")));
        }
        if let Some(codec) = &details.codec {
            rows.push(fact("Codec", codec.clone()));
        }
        if let Some(tables) = details.tables {
            rows.push(fact("Tables", tables.to_string()));
        }
        for (label, value) in [
            ("Resolution", &details.resolution),
            ("Colour space", &details.colour_space),
            ("Colour profile", &details.colour_profile),
        ] {
            if let Some(value) = value {
                rows.push(fact(label, value.clone()));
            }
        }
        for (key, value) in &details.frontmatter {
            rows.push(fact(key, value.clone()));
        }
        if let Some(warning) = &details.frontmatter_warning {
            rows.push(fact("Frontmatter", warning.clone()));
        }
        let parent =
            shown.path.rsplit_once('/').map_or(
                "/",
                |(parent, _)| if parent.is_empty() { "/" } else { parent },
            );
        rows.push(PaneFact {
            label: "Where".to_owned(),
            value: parent.to_owned(),
            middle: true,
        });
        rows
    }

    /// What the pane draws now.
    pub fn data(&self) -> PaneData {
        let Some(shown) = &self.shown else {
            return PaneData::default();
        };
        let mut data = PaneData {
            icon: RowIcon::File {
                path: shown.path.clone(),
                folder: false,
                picture: None,
            },
            title: shown.title.clone(),
            light: self.light,
            zoom: self.zoom as f32,
            information_open: self.information_open,
            file: shown.path.clone(),
            switching: self.leaving.is_some(),
            ..PaneData::default()
        };
        match &shown.details {
            None => {}
            Some(Err(message)) => data.body = PaneBody::Message(message.clone()),
            Some(Ok(details)) => {
                data.summary = format!("{} · {}", details.file_type, file_size(details.size_bytes));
                data.controls_enabled = true;
                data.facts = self.facts(shown, details);
                data.label = if details.truncated {
                    "First 256 KiB".to_owned()
                } else if details.kind == FileKind::Pdf {
                    format!(
                        "{} / {}",
                        self.page_in_view(details) + 1,
                        details.pages.len()
                    )
                } else {
                    "Preview".to_owned()
                };
                data.body = match details.kind {
                    FileKind::Pdf | FileKind::Image | FileKind::Animation => PaneBody::Pages {
                        pages: details
                            .pages
                            .iter()
                            .zip(&shown.slots)
                            .enumerate()
                            .map(|(index, (size, slot))| PanePage {
                                key: format!("{}#{index}@{}", shown.path, slot.asked),
                                width: size.width as f32,
                                height: size.height as f32,
                                shown_width: Self::page_width(self.zoom, details, index) as f32,
                                image: slot.image.clone(),
                                error: slot.error.clone(),
                            })
                            .collect(),
                        sheets: details.kind == FileKind::Pdf,
                    },
                    FileKind::Text => match &details.rendered_text {
                        Some(html) => PaneBody::Rich { html: html.clone() },
                        None => PaneBody::Text {
                            text: details.text.clone(),
                            plain: details.plain,
                        },
                    },
                    FileKind::Database => match &shown.table {
                        Some(table) => PaneBody::Database(DbView {
                            tables: table.data.tables.clone(),
                            table: table.data.table.clone(),
                            columns: table.data.columns.clone(),
                            rows: table.data.rows.clone(),
                            offset: table.data.offset,
                            has_more: table.data.has_more,
                            loading: table.request.is_some(),
                            error: table.error.clone(),
                        }),
                        None => {
                            PaneBody::Message("This database has no tables to show.".to_owned())
                        }
                    },
                    FileKind::Video | FileKind::Audio | FileKind::Other => PaneBody::Message(
                        "This kind of file shows its details only; there is nothing to draw."
                            .to_owned(),
                    ),
                };
            }
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_day_month_year_and_the_time() {
        let text = date_text(1_700_000_000.0);
        // The time zone is the machine's, so the day may differ; the shape does not.
        assert_eq!(text.len(), "14 Nov 2023, 22:13".len(), "{text:?}");
        assert!(text.contains(", "));
    }

    #[test]
    fn the_zoom_stays_between_half_and_four_and_steps_by_a_quarter_more() {
        let mut controller = Controller::with_command(None, LateWaker::new());
        controller.shown = Some(Shown {
            path: "/x/a.txt".to_owned(),
            title: "a.txt".to_owned(),
            info: None,
            details: Some(Err("no".to_owned())),
            slots: Vec::new(),
            table: None,
        });
        controller.act(PaneAction::ZoomIn);
        assert!((controller.zoom - 1.25).abs() < 1e-9);
        for _ in 0..20 {
            controller.act(PaneAction::ZoomIn);
        }
        assert_eq!(controller.zoom, ZOOM_MAX);
        for _ in 0..40 {
            controller.act(PaneAction::ZoomOut);
        }
        assert_eq!(controller.zoom, ZOOM_MIN);
        controller.act(PaneAction::Fit);
        assert_eq!(controller.zoom, 1.0);
    }
    #[test]
    fn another_file_waits_for_the_fade_and_the_same_file_cancels_it() {
        let mut controller = Controller::with_command(None, LateWaker::new());
        controller.shown = Some(Shown {
            path: "/x/a.txt".to_owned(),
            title: "a.txt".to_owned(),
            info: None,
            details: Some(Err("no".to_owned())),
            slots: Vec::new(),
            table: None,
        });
        let next = Some(("/x/b.txt".to_owned(), "b.txt".to_owned()));
        controller.show(next.clone());
        assert!(controller.data().switching, "the pane fades out first");
        assert_eq!(
            controller.data().file,
            "/x/a.txt",
            "and still shows the old file"
        );
        assert!(controller.next_due().is_some());
        // The old file is wanted again before the fade ended: nothing changes.
        controller.show(Some(("/x/a.txt".to_owned(), "a.txt".to_owned())));
        assert!(!controller.data().switching);
        assert_eq!(controller.next_due(), None);
        // The fade ends: the next file is the one shown.
        controller.show(next);
        controller.leaving = controller
            .leaving
            .take()
            .map(|(_, wanted)| (Instant::now() - Duration::from_millis(1), wanted));
        assert!(controller.pump());
        assert_eq!(controller.data().file, "/x/b.txt");
        assert!(!controller.data().switching);
    }

    #[test]
    fn pages_in_view_are_the_ones_within_a_viewport_above_and_two_below() {
        let boxes = |zoom: f64| {
            let details = Details {
                kind: FileKind::Pdf,
                file_type: String::new(),
                size_bytes: 0,
                created: None,
                modified: 0.0,
                pages: (0..10)
                    .map(|_| crate::preview::PageSize {
                        width: 100.0,
                        height: 141.0,
                    })
                    .collect(),
                text: String::new(),
                rendered_text: None,
                plain: false,
                truncated: false,
                duration: None,
                dimensions: None,
                codec: None,
                tables: None,
                content_created: None,
                resolution: None,
                colour_space: None,
                colour_profile: None,
                frontmatter: Vec::new(),
                frontmatter_warning: None,
                table: None,
            };
            Controller::page_boxes(zoom, &details)
        };
        let pages = boxes(1.0);
        assert_eq!(pages.len(), 10);
        assert_eq!(pages[0].0, PAGE_MARGIN);
        let width = VIEWPORT_WIDTH;
        assert!((pages[0].1 - width * 1.41).abs() < 1e-6);
        assert!((pages[1].0 - (PAGE_MARGIN + pages[0].1 + PAGE_GAP)).abs() < 1e-6);
        assert!(
            boxes(2.0)[0].1 > pages[0].1 * 1.99,
            "a page is as tall as its zoomed width"
        );
    }
}
