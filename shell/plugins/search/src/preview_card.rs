//! The file in the preview pane: asking the worker for it, what came back, and the pane's own state (`SearchPreview.qml`).

use std::sync::Arc;

use bingux_shell_host::LateWaker;
use bingux_ui::desktop::{PaneAction, PaneBody, PaneFact, PanePage, RowIcon};

use crate::preview::{
    Details, FileKind, Worker, details_of, file_size, helper_command, image_bytes,
};

/// How many pages are rasterised at once: the first ones, which the pane shows.
const PAGES_AT_ONCE: usize = 4;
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

/// The file in the pane.
struct Shown {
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
}

/// The text of marked-up text: tags go, line ends stay, and the entities of HTML are what they stand for.
pub fn plain_of_markup(markup: &str) -> String {
    let mut text = String::with_capacity(markup.len());
    let mut chars = markup.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '<' {
            text.push(c);
            continue;
        }
        let mut tag = String::new();
        for next in chars.by_ref() {
            if next == '>' {
                break;
            }
            tag.push(next);
        }
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let closing = tag.starts_with('/');
        match (name.as_str(), closing) {
            ("br" | "hr", _) => text.push('\n'),
            (
                "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre"
                | "table",
                true,
            ) => {
                text.push('\n');
            }
            ("td" | "th", true) => text.push('\t'),
            ("li", false) => text.push_str("• "),
            _ => {}
        }
    }
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim_end()
        .to_owned()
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
    /// A pane with no file, over the worker `helper_dir` names (or `$BINGUX_PREVIEW_HELPER`).
    pub fn new(helper_dir: Option<&str>, waker: LateWaker) -> Self {
        Self {
            worker: Worker::start(helper_command(helper_dir), waker),
            shown: None,
            zoom: 1.0,
            light: false,
            information_open: true,
        }
    }

    /// Prepares these files in advance.
    pub fn preload(&self, paths: Vec<String>) {
        self.worker.preload(paths);
    }

    /// The file whose preview is wanted, or none.
    pub fn show(&mut self, wanted: Option<(String, String)>) {
        let same = match (&self.shown, &wanted) {
            (Some(shown), Some((path, _))) => shown.path == *path,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(old) = self.shown.take() {
            self.cancel(&old);
        }
        self.zoom = 1.0;
        if let Some((path, title)) = wanted {
            let info = self.worker.request(vec!["info".to_owned(), path.clone()]);
            self.shown = Some(Shown {
                path,
                title,
                info: Some(info),
                details: None,
                slots: Vec::new(),
            });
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

    /// Asks for the first pages at the width they are drawn at, twice over.
    fn request_pages(&mut self) {
        let Self {
            worker,
            shown,
            zoom,
            ..
        } = self;
        let Some(shown) = shown.as_mut() else {
            return;
        };
        let Some(Ok(details)) = shown.details.as_ref() else {
            return;
        };
        let count = details.pages.len().min(PAGES_AT_ONCE);
        for index in 0..count {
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

    /// Takes what the worker answered. Returns whether the pane has something new to draw.
    pub fn pump(&mut self) -> bool {
        let answers = self.worker.take();
        let mut changed = false;
        for (id, data) in answers {
            let Some(shown) = self.shown.as_mut() else {
                continue;
            };
            if shown.info == Some(id) {
                shown.info = None;
                let details = details_of(&data);
                if let Ok(details) = &details {
                    shown.slots = details.pages.iter().map(|_| Slot::default()).collect();
                }
                shown.details = Some(details);
                self.request_pages();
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
            PaneAction::Background => self.light = !self.light,
            PaneAction::ZoomOut => self.set_zoom(self.zoom / ZOOM_BUTTON),
            PaneAction::ZoomIn => self.set_zoom(self.zoom * ZOOM_BUTTON),
            PaneAction::ZoomReset | PaneAction::Fit => self.set_zoom(1.0),
            PaneAction::Information => self.information_open = !self.information_open,
        }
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
            },
            title: shown.title.clone(),
            light: self.light,
            zoom: self.zoom as f32,
            information_open: self.information_open,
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
                    format!("1 / {}", details.pages.len())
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
                                image: slot.image.clone(),
                                error: slot.error.clone(),
                            })
                            .collect(),
                        sheets: details.kind == FileKind::Pdf,
                    },
                    FileKind::Text => PaneBody::Text {
                        text: details
                            .rendered_text
                            .as_deref()
                            .map_or_else(|| details.text.clone(), plain_of_markup),
                        plain: details.plain && details.rendered_text.is_none(),
                    },
                    FileKind::Video | FileKind::Audio | FileKind::Database | FileKind::Other => {
                        PaneBody::Message(
                            "This kind of file shows its details only; there is nothing to draw."
                                .to_owned(),
                        )
                    }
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
    fn markup_loses_its_tags_and_keeps_its_lines() {
        let html = "<h1>Title</h1><p>One &amp; two</p><ul><li>a</li><li>b</li></ul><table><tr><td>x</td><td>y</td></tr></table>";
        let text = plain_of_markup(html);
        assert!(text.starts_with("Title\nOne & two\n"), "{text:?}");
        assert!(text.contains("x\ty"), "{text:?}");
    }

    #[test]
    fn a_date_is_day_month_year_and_the_time() {
        let text = date_text(1_700_000_000.0);
        // The time zone is the machine's, so the day may differ; the shape does not.
        assert_eq!(text.len(), "14 Nov 2023, 22:13".len(), "{text:?}");
        assert!(text.contains(", "));
    }

    #[test]
    fn the_zoom_stays_between_half_and_four_and_steps_by_a_quarter_more() {
        let mut controller = Controller::new(None, LateWaker::new());
        controller.shown = Some(Shown {
            path: "/x/a.txt".to_owned(),
            title: "a.txt".to_owned(),
            info: None,
            details: Some(Err("no".to_owned())),
            slots: Vec::new(),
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
}
