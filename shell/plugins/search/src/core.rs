//! The plugin's one object: the model, the daemon, the launch feedback and the card's popup, on the plugin's thread.
//!
//! Everything that happens reaches [`Core::pump`]: the daemon's records, the feedback's answers, what the tree said ([`Msg`]),
//! the keys and the pointer the content in front of the tree took, and the time. A pump reads them in that order, hands them to
//! the [`Model`], does what the model asks ([`Out`]), and publishes the new [`CardView`] to the tree.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::panels;
use bingux_shell_host::{
    Content, Curve, Handle, Hooks, Motion, OutputInfo, PopupId, PopupMotion, PopupSpec, Rect, Waker,
};
use bingux_ui::desktop::{FieldAction, RowIcon, burst_edge};
use bingux_ui::embed::Shared;
use bingux_ui::wheel::WheelStep;
use gnoblin::Val;

use crate::browser::Focus;
use crate::content::{BurstContent, PaneContent};
use crate::daemon::{Daemon, Event};
use crate::early::Early;
use crate::events;
use crate::feedback::Feedback;
use crate::layout::{self, Area};
use crate::model::{Key, Launched, Model, Out};
use crate::preview_card::{Controller, PaneData};
use crate::protocol::SearchResult;
use crate::thumbs::Thumbs;
use crate::tip::Tip;
use crate::ui::{Bus, Edit, MenuAsk, Msg};
use crate::view::{self, CardView, body_view, card_view};
use crate::words;

/// How long the card's height and top take to follow its content (`Theme.searchMotion`).
const FOLLOW: Duration = Duration::from_millis(90);
/// How long the card fades out when it goes (`Theme.searchExitMotion`).
const FADE_OUT: f64 = 0.065;
/// How long the preview takes to appear and to go (`Theme.previewOpenMotion`, `previewCloseMotion`), and how far it slides.
const PREVIEW_IN: f64 = 0.2;
const PREVIEW_OUT: f64 = 0.15;
/// The wheel over a path line that runs past its room: 40 px a notch (`angleDelta / 3` of 120), a touchpad's delta as it is
/// (`SearchResult.qml:547`).
const PATH_WHEEL: WheelStep = WheelStep::pixels(40.0);
/// Ctrl and the wheel over the card zoom the preview: a step a notch, fractional (`SearchOverlay.qml:1633`:
/// `pixelDelta.y / 40` or `angleDelta.y / 120`).
pub const ZOOM_WHEEL: WheelStep = WheelStep::steps(1.0, 40.0).smooth();
/// How long the launch effect lives: its motion and a little more.
const EFFECT_LIFE: Duration = Duration::from_millis(300);
/// A tween that does nothing is still a tween: the card appears at once, in this many seconds.
const APPEAR: f64 = 0.001;

/// What the config block says.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// What the bar reserves at the top of the output.
    pub bar_height: f64,
    /// The daemon's socket; none without a runtime directory.
    pub socket: Option<std::path::PathBuf>,
    /// The `[previews]` section of the configuration.
    pub previews: PreviewPrefs,
}

/// What the `[previews]` section of `bingux.toml` says, as the card uses it (`design/surfaces/search.md`, "Data").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewPrefs {
    /// `previews.enabled`: whether a file can be previewed at all.
    pub enabled: bool,
    /// `previews.prewarm`: whether the files near the selection are prepared in advance.
    pub prewarm: bool,
    /// `previews.max_megabytes`, in bytes: the largest file the worker prepares. The worker enforces it too, with the
    /// message the pane shows; the card uses it not to prepare in advance what the worker would refuse.
    pub max_bytes: u64,
}

impl Default for PreviewPrefs {
    fn default() -> Self {
        Self::of(&bingux_config::schema::Previews::default())
    }
}

impl PreviewPrefs {
    /// The preferences a configuration holds. `max_megabytes` is held to 1 to 20, the range the schema accepts and the cap
    /// the worker applies whatever the file says.
    pub fn of(previews: &bingux_config::schema::Previews) -> Self {
        Self {
            enabled: previews.enabled,
            prewarm: previews.prewarm,
            max_bytes: u64::try_from(previews.max_megabytes.clamp(1, 20)).unwrap_or(20) * 1_000_000,
        }
    }

    /// Of the files near the selection, the ones worth preparing in advance: none when prewarming is off, and not a file the
    /// worker would refuse for its size.
    pub fn prewarm(&self, paths: Vec<String>) -> Vec<String> {
        if !self.prewarm {
            return Vec::new();
        }
        paths
            .into_iter()
            .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() <= self.max_bytes))
            .collect()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bar_height: 32.0,
            socket: crate::daemon::default_socket(),
            previews: PreviewPrefs::default(),
        }
    }
}

/// A plugin event to send: a name and its arguments.
pub type Emit = Rc<dyn Fn(&str, Vec<Val>)>;

/// The card's size and top following its content over 90 ms (`Behavior on height` and `on y`).
#[derive(Clone, Copy, Debug)]
struct Follow {
    from: Rect,
    to: Rect,
    start: Instant,
}

impl Follow {
    fn at(&self, now: Instant) -> (Rect, bool) {
        let t = (now.saturating_duration_since(self.start).as_secs_f64() / FOLLOW.as_secs_f64())
            .clamp(0.0, 1.0);
        let eased = Curve::OutCubic.value(t);
        let lerp = |from: f64, to: f64| from + (to - from) * eased;
        (
            Rect::new(
                lerp(self.from.x, self.to.x),
                lerp(self.from.y, self.to.y),
                lerp(self.from.width, self.to.width),
                lerp(self.from.height, self.to.height),
            ),
            t < 1.0,
        )
    }
}

/// The threads the card's data comes from.
pub struct Workers {
    pub daemon: Daemon,
    pub feedback: Feedback,
    pub preview: Controller,
    pub thumbs: Thumbs,
}

/// The plugin's state. Shared as `Rc<RefCell<Core>>`: a method never calls into a tree, so it never meets itself.
pub struct Core {
    pub model: Model,
    daemon: Daemon,
    feedback: Feedback,
    thumbs: Thumbs,
    handle: Handle,
    waker: Option<Waker>,
    outputs: Box<dyn Fn() -> Vec<OutputInfo>>,
    emit: Emit,
    focus: Focus,
    config: Config,
    /// The keys the input filter holds for the card until it has the keyboard, and which opening of the card they are of.
    pub early: Arc<Early>,
    generation: u64,
    pub view: Shared<CardView>,
    pub edit: Shared<Edit>,
    /// The application menu that was asked for, and the row it is of.
    pub menu: Shared<Option<MenuAsk>>,
    menu_result: Option<SearchResult>,
    menu_serial: u64,
    pub flat: Shared<bool>,
    pub bus: Bus,
    /// The preview pane: what it draws, what it says, and the worker behind it.
    pub pane: Shared<PaneData>,
    pub pane_bus: Bus,
    preview: Controller,
    pane_popup: Option<PopupId>,
    pane_shown: Option<Rect>,
    /// The launch effect's popup and when it goes.
    effect: Option<(PopupId, Instant)>,
    /// The clear button's tooltip.
    tip: Tip,
    /// What the dock keeps under the card (`dockSafeInset`, `shell.qml:209`): its edge when it is shown, else 0. A cell the plugin
    /// shares, so an update that comes while the core is borrowed is kept, and the next turn of an open card finds it
    /// (the next turn's `settle`); the QML's `searchUsableBottom` is a live binding to it.
    dock: Rc<Cell<f64>>,
    me: Weak<RefCell<Core>>,
    edit_serial: u64,
    popup: Option<PopupId>,
    output: Option<OutputInfo>,
    /// Where the card is, and where it is going.
    shown: Option<Rect>,
    follow: Option<Follow>,
    /// The last turn's time, so a call between turns (the export `search::open`) has one.
    now: Instant,
}

impl Core {
    pub fn new(
        config: Config,
        workers: Workers,
        handle: Handle,
        outputs: Box<dyn Fn() -> Vec<OutputInfo>>,
        emit: Emit,
        focus: Focus,
        early: Arc<Early>,
    ) -> Self {
        let area = Area {
            width: 0.0,
            height: 0.0,
            bar: config.bar_height,
            dock: Edge::absent().search_inset(),
        };
        let Workers {
            daemon,
            feedback,
            preview,
            thumbs,
        } = workers;
        Self {
            model: Model::new(area, config.previews.enabled),
            daemon,
            feedback,
            thumbs,
            handle,
            waker: None,
            outputs,
            emit,
            focus,
            config,
            dock: Rc::new(Cell::new(Edge::absent().search_inset())),
            early,
            generation: 0,
            view: Shared::new(CardView {
                placeholder: String::new(),
                status: String::new(),
                hint: String::new(),
                read_only: false,
                body: None,
                rows: Vec::new(),
                list_height: 0.0,
                scroll: 0.0,
            }),
            edit: Shared::new(None),
            menu: Shared::new(None),
            menu_result: None,
            menu_serial: 0,
            flat: Shared::new(false),
            bus: Bus::default(),
            pane: Shared::new(PaneData::default()),
            pane_bus: Bus::default(),
            preview,
            pane_popup: None,
            pane_shown: None,
            effect: None,
            tip: Tip::default(),
            me: Weak::new(),
            edit_serial: 0,
            popup: None,
            output: None,
            shown: None,
            follow: None,
            now: Instant::now(),
        }
    }

    /// The cell the dock's inset is kept in, for the plugin to write when it hears the dock while the core is borrowed.
    pub fn dock_cell(&self) -> Rc<Cell<f64>> {
        Rc::clone(&self.dock)
    }

    /// Lays the card out for the dock's inset as it is now; whether that was a change.
    fn take_dock(&mut self) -> bool {
        let area = self.model.area();
        let dock = self.dock.get();
        if area.dock == dock {
            return false;
        }
        self.model.set_area(Area { dock, ..area });
        true
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    /// Tells the core which `Rc` it lives in, for the contents of the popups it opens.
    pub fn set_me(&mut self, me: Weak<RefCell<Core>>) {
        self.me = me;
    }

    pub fn is_open(&self) -> bool {
        self.model.is_open()
    }

    /// The text in the search field.
    pub fn query(&self) -> &str {
        self.model.text()
    }

    pub fn popup(&self) -> Option<PopupId> {
        self.popup
    }

    /// The output that hosts the card: the one named, else the primary, else the first that is on.
    fn pick_output(&self, hint: Option<&str>) -> Option<OutputInfo> {
        let outputs: Vec<OutputInfo> = (self.outputs)()
            .into_iter()
            .filter(|output| output.enabled && output.width > 0.0)
            .collect();
        hint.and_then(|connector| outputs.iter().find(|o| o.connector == connector).cloned())
            .or_else(|| outputs.iter().find(|o| o.primary).cloned())
            .or_else(|| outputs.first().cloned())
    }

    // ---- opening and closing ----------------------------------------------------------------------------------------

    /// Opens the card on the output `hint` names, or the primary one. Returns the content's parts when a card is to be made:
    /// the caller builds the popup, because the content needs the shared core.
    pub fn begin_open(&mut self, hint: Option<&str>) -> Option<(OutputInfo, Rect)> {
        if self.model.is_open() {
            return None;
        }
        let Some(output) = self.pick_output(hint) else {
            // A tap that began holding keys for a card that cannot come must not go on holding them.
            self.early.end();
            return None;
        };
        self.generation = self.early.begin();
        let area = Area {
            width: output.width,
            height: output.height,
            bar: self.config.bar_height,
            dock: self.dock.get(),
        };
        self.model.set_area(area);
        self.model.open(&mut self.daemon);
        self.menu.set(None);
        self.output = Some(output.clone());
        let rect = self.target(0.0);
        self.shown = Some(rect);
        self.follow = None;
        (self.emit)(panels::OPENED, vec![Val::Text(events::PANEL.to_owned())]);
        Some((output, rect))
    }

    /// The card's rectangle on the output now, for the body message `body` tall: where it is going.
    fn target(&self, body_height: f64) -> Rect {
        let area = self.model.area();
        let output = self.output.as_ref();
        let (x, y) = output.map_or((0.0, 0.0), |output| (output.x, output.y));
        let height = self.model.card_height(body_height).round();
        Rect::new(
            x + area.card_x().round(),
            y + area.card_top(height).round(),
            area.card_width().round(),
            height,
        )
    }

    /// The popup was asked for with this spec.
    pub fn spec(&self, rect: Rect) -> PopupSpec {
        let mut spec = PopupSpec::new("bingux-search", rect, (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.close_on_escape = false;
        spec.keyboard = true;
        spec.motion = Some(PopupMotion {
            seconds: APPEAR,
            curve: Curve::OutCubic,
            slide: 0.0,
            close: Some((FADE_OUT, Curve::OutCubic)),
        });
        spec
    }

    /// Notes the popup that was made for the card.
    pub fn opened(&mut self, id: PopupId) {
        self.popup = Some(id);
    }

    /// What the tree and the daemon say to a press outside the card.
    pub fn dismissed(&mut self) {
        let now = self.now;
        self.model.close(&mut self.daemon, None);
        self.settle(now);
    }

    /// Puts `text` in the field and searches for it (the export `search::query`).
    pub fn type_text(&mut self, text: &str) {
        let now = self.now;
        self.act(FieldAction::SetText(text.to_owned()));
        self.model.text_changed(text, &mut self.daemon, now);
        self.settle(now);
    }

    pub fn toggle(&mut self) -> bool {
        if self.model.is_open() {
            self.close();
            false
        } else {
            true
        }
    }

    pub fn close(&mut self) {
        let now = self.now;
        self.model.close(&mut self.daemon, None);
        self.settle(now);
    }

    // ---- the turn ---------------------------------------------------------------------------------------------------

    /// Takes everything that is waiting and runs what is due at `now`.
    pub fn pump(&mut self, now: Instant) {
        self.now = now;
        for event in self.daemon.take() {
            match event {
                Event::State(state) => self.model.connection_changed(state, &mut self.daemon, now),
                Event::Record(record) => self.model.record(record, &mut self.daemon, now),
            }
        }
        self.thumbs.take();
        for token in self.feedback.take() {
            self.model.feedback_begun(&token, &mut self.daemon);
        }
        for message in self.bus.take() {
            match message {
                Msg::Text(text) => self.model.text_changed(&text, &mut self.daemon, now),
                Msg::Reading(reading) => self.model.field_read(reading),
                Msg::TryAgain => self.model.submit(&mut self.daemon, now),
                Msg::Pane(action) => self.preview.act(action),
                Msg::Zoom(steps) => self.preview.zoom_by(steps),
                Msg::ResetZoom => self.preview.reset_zoom(),
                Msg::ClearHover(anchor) => self.tip.hovered(anchor, now),
                Msg::View(view) => self.preview.set_view(view),
                Msg::MenuOpen => {
                    if let Some(result) = self.menu_result.take() {
                        self.model.activate(result, None, now);
                    }
                }
                Msg::MenuPin(pinned) => {
                    if let Some(id) = self.menu_result.take().and_then(|result| result.desktop_id) {
                        (self.emit)(events::DOCK_PIN, vec![Val::Text(id), Val::Bool(pinned)]);
                    }
                }
            }
        }
        for message in self.pane_bus.take() {
            match message {
                Msg::Pane(action) => self.preview.act(action),
                Msg::Zoom(steps) => self.preview.zoom_by(steps),
                Msg::ResetZoom => self.preview.reset_zoom(),
                Msg::View(view) => self.preview.set_view(view),
                Msg::Text(_)
                | Msg::Reading(_)
                | Msg::TryAgain
                | Msg::ClearHover(_)
                | Msg::MenuOpen
                | Msg::MenuPin(_) => {}
            }
        }
        self.preview.pump();
        if let Some((id, due)) = self.effect
            && now >= due
        {
            self.handle.close_popup(id);
            self.effect = None;
        }
        self.model.tick(&mut self.daemon, now);
        let output = self
            .output
            .as_ref()
            .map(|output| Rect::new(output.x, output.y, output.width, output.height));
        self.tip.pump(
            now,
            &self.handle,
            self.shown,
            output,
            &self.flat,
            words::CLEAR_TIP,
        );
        self.settle(now);
    }

    /// A key of the card's, for the model; `true` when the model took it.
    pub fn key(&mut self, key: Key, now: Instant) -> bool {
        self.now = now;
        let taken = self.model.key(key, &mut self.daemon, now);
        self.settle(now);
        taken
    }

    pub fn pointer_moved(&mut self, point: (f64, f64), now: Instant) {
        let body = self.body_height();
        self.model.pointer_moved(point, body);
        self.settle(now);
    }

    pub fn clicked(&mut self, point: (f64, f64), secondary: bool, now: Instant) -> bool {
        self.now = now;
        let body = self.body_height();
        let taken = self.model.clicked(point, secondary, body, now);
        self.settle(now);
        taken
    }

    pub fn wheel(&mut self, notches: f64, now: Instant) {
        self.model.wheel(notches);
        self.settle(now);
    }

    /// The wheel turned at `point` of the card: a path line that runs past its room scrolls sideways (40 px a notch, as the QML's
    /// `angleDelta / 3`), anything else scrolls the list.
    pub fn wheel_at(&mut self, point: (f64, f64), notches: f64, now: Instant) {
        let body = self.body_height();
        if let Some(index) = self.model.subtitle_at(point, body) {
            let overflow = crate::view::subtitle_overflow(&self.model, index);
            if overflow > 0.0 {
                self.model
                    .scroll_path(index, PATH_WHEEL.units_for_notches(notches), overflow);
                self.settle(now);
                return;
            }
        }
        self.wheel(notches, now);
    }

    /// The menu's popup opened or closed (`appMenu.visible`): the rows stop hearing the pointer while it is up, and the field has
    /// the focus again when it goes (`onVisibleChanged: focusSearchInput`).
    pub fn set_menu_open(&mut self, open: bool) {
        if self.model.menu_open() == open {
            return;
        }
        self.model.set_menu_open(open);
        if !open {
            // The ask is spent: a card opened later builds a new tree, which would open the menu again for an ask that is still there.
            self.menu.set(None);
        }
        if !open && self.model.is_open() {
            self.act(FieldAction::Focus);
        }
    }

    /// Where the card's top left is in global logical pixels, which is what the popups it opens are placed against.
    pub fn card_origin(&self) -> Option<(f64, f64)> {
        self.shown.map(|rect| (rect.x, rect.y))
    }

    /// Where the preview pane's top left is in global logical pixels, which is what the popups it opens are placed against.
    pub fn pane_origin(&self) -> Option<(f64, f64)> {
        let rest = self.pane_rect(self.shown?)?;
        let top = self.pane_shown.map_or(rest.y, |shown| shown.y);
        Some((rest.x, top))
    }

    /// Whether a point of the card is over a row of the list (`None` when it is not over the list at all).
    pub fn over_list(&self, point: (f64, f64)) -> bool {
        self.model.row_at(point, self.body_height()).is_some()
    }

    fn body_height(&self) -> f64 {
        body_view(&self.model).map_or(0.0, |body| body.height())
    }

    /// Does what the model asked for, then publishes the view and moves the card to follow it.
    fn settle(&mut self, now: Instant) {
        self.take_dock();
        for out in self.model.take_out() {
            self.apply(out);
        }
        if self.model.is_open() {
            for row in self.model.rows() {
                if let Some(path) = view::file_path(&row.result) {
                    self.thumbs.request(path);
                }
            }
            let thumbs = &self.thumbs;
            let view = card_view(&mut self.model, &|path| thumbs.picture(path));
            self.view.set(view);
        }
        self.update_pane();
        self.place(now);
        let blocked = self.follow.is_some();
        self.model.set_blocked(blocked);
    }

    fn apply(&mut self, out: Out) {
        match out {
            Out::Field(action) => self.act(action),
            Out::FeedbackBegin { token, name } => self.feedback.begin(&token, &name),
            Out::FeedbackEnd(token) => self.feedback.end(&token),
            Out::DockStart { id, name } => {
                (self.emit)(events::DOCK_START, vec![Val::Text(id), Val::Text(name)]);
            }
            Out::DockEnd(id) => (self.emit)(events::DOCK_END, vec![Val::Text(id)]),
            Out::Close { launched } => {
                self.early.end();
                self.tip.clear(&self.handle);
                if let Some(id) = self.popup.take() {
                    self.handle.close_popup(id);
                }
                let card = self.shown.take();
                self.follow = None;
                self.pane_popup = None;
                self.pane_shown = None;
                self.preview.show(None);
                (self.emit)(panels::CLOSED, vec![Val::Text(events::PANEL.to_owned())]);
                if let Some(launched) = &launched
                    && matches!(
                        launched.result.provider_id.as_str(),
                        "web" | "web-suggestions"
                    )
                {
                    // The card goes first: the compositor would otherwise give the keyboard back to the window under it.
                    (self.focus)(&launched.result.title);
                }
                if let (Some(launched), Some(card)) = (launched, card) {
                    self.burst(&launched, card);
                }
            }
            Out::Preload(paths) => {
                let wanted = self.config.previews.prewarm(paths);
                if !wanted.is_empty() {
                    self.preview.preload(wanted);
                }
            }
            Out::AppMenu { result, at } => {
                self.tip.clear(&self.handle);
                let pinned = result
                    .desktop_id
                    .as_deref()
                    .is_some_and(crate::dock::is_pinned);
                self.menu_serial += 1;
                let output = self.output.as_ref().map_or((0.0, 0.0), |output| {
                    (output.width as f32, output.height as f32)
                });
                self.menu_result = Some(result);
                self.menu.set(Some(MenuAsk {
                    serial: self.menu_serial,
                    at: (at.0 as f32, at.1 as f32),
                    pinned,
                    output,
                }));
            }
        }
    }

    /// The icon a launched row had, as the burst draws it.
    fn burst_icon(&self, launched: &Launched) -> RowIcon {
        let result = &launched.result;
        if matches!(result.provider_id.as_str(), "web" | "web-suggestions") {
            return RowIcon::Symbolic("system-search-symbolic".to_owned());
        }
        if result.provider_id == "files" && result.subtitle.starts_with('/') {
            return RowIcon::File {
                path: result.subtitle.clone(),
                folder: result.kind == crate::protocol::Kind::Folder,
                picture: self.thumbs.picture(&result.subtitle),
            };
        }
        match result.icon.as_str() {
            "" => RowIcon::App("application-x-executable".to_owned()),
            name if name.ends_with("-symbolic") => RowIcon::Symbolic(name.to_owned()),
            name => RowIcon::App(name.to_owned()),
        }
    }

    /// Plays the launch effect: a popup that takes no input, over the card's place, that goes when its motion is over
    /// (`SearchLaunchEffect.qml`).
    fn burst(&mut self, launched: &Launched, card: Rect) {
        let Some(output) = self.output.clone() else {
            return;
        };
        let edge = launched.edge as f32;
        let side = f64::from(burst_edge(edge));
        let centre = (card.x + launched.from.0, card.y + launched.from.1);
        let rect = Rect::new(centre.0 - side / 2.0, centre.1 - side / 2.0, side, side);
        let icon = self.burst_icon(launched);
        let flat = self.flat.clone();
        let mut spec = PopupSpec::new("bingux-search-launch", rect, (side, side));
        spec.rect = Some(rect);
        spec.free = true;
        spec.input = false;
        spec.keyboard = false;
        spec.close_on_escape = false;
        let id = self.handle.open_popup_with(move || {
            let content = BurstContent::new(icon, edge, flat, output.scale);
            Some((spec, Box::new(content) as Box<dyn Content>))
        });
        self.effect = Some((id, self.now + EFFECT_LIFE));
    }

    /// Opens, moves and closes the preview pane to follow the model, and tells the worker which file is wanted.
    fn update_pane(&mut self) {
        let wanted = self
            .model
            .previewable()
            .filter(|_| self.model.preview_open() && self.model.is_open())
            .map(|result| (result.subtitle.clone(), result.title.clone()));
        self.preview.show(wanted.clone());
        if wanted.is_some() {
            let mut data = self.preview.data();
            data.output = self.output.as_ref().map_or((0.0, 0.0), |output| {
                (output.width as f32, output.height as f32)
            });
            if let RowIcon::File { path, picture, .. } = &mut data.icon {
                self.thumbs.request(path);
                *picture = self.thumbs.picture(path);
            }
            self.pane.set(data);
        }
        match (wanted.is_some(), self.pane_popup) {
            (true, None) => self.open_pane(),
            (false, Some(id)) => {
                // Beside the card it slides back the way it came while it fades (`SearchOverlay.qml:1551-1564`: the x and the
                // opacity both follow `reveal`).
                if let Some(start) = self
                    .pane_shown
                    .filter(|_| self.model.area().preview_beside())
                {
                    self.handle.animate_popup(
                        id,
                        Motion {
                            property: "x",
                            to: start.x,
                            seconds: PREVIEW_OUT,
                            delay: 0.0,
                            curve: Curve::OutCubic,
                        },
                    );
                }
                self.handle.close_popup(id);
                self.pane_popup = None;
                self.pane_shown = None;
            }
            _ => {}
        }
    }

    /// Where the preview is for a card at `card`: beside it, or over it when there is no room.
    fn pane_rect(&self, card: Rect) -> Option<Rect> {
        let output = self.output.as_ref()?;
        let area = self.model.area();
        let in_layer = card.y - output.y - area.bar;
        Some(Rect::new(
            (output.x + area.preview_x()).round(),
            (output.y + area.preview_top(in_layer)).round(),
            area.preview_width().round(),
            area.preview_height().round(),
        ))
    }

    fn open_pane(&mut self) {
        let (Some(card), Some(output), Some(me), Some(parent)) = (
            self.shown,
            self.output.clone(),
            self.me.upgrade(),
            self.popup,
        ) else {
            return;
        };
        let Some(rect) = self.pane_rect(card) else {
            return;
        };
        let area = self.model.area();
        // Beside the card it slides in from the card's side.
        let slide = if area.preview_beside() {
            layout::PREVIEW_SLIDE
        } else {
            0.0
        };
        let start = Rect::new(rect.x - slide, rect.y, rect.width, rect.height);
        let mut spec = PopupSpec::new("bingux-search-preview", start, (rect.width, rect.height));
        spec.rect = Some(start);
        spec.keyboard = false;
        spec.close_on_escape = false;
        spec.parent = Some(parent);
        spec.motion = Some(PopupMotion {
            seconds: PREVIEW_IN,
            curve: Curve::OutCubic,
            slide: 0.0,
            close: Some((PREVIEW_OUT, Curve::OutCubic)),
        });
        // The core is borrowed already, by the call that came here: its own fields, not `me`.
        let (data, bus, flat) = (self.pane.clone(), self.pane_bus.clone(), self.flat.clone());
        let caps = self.handle.caps();
        let id = self.handle.open_popup_with(move || {
            let mut content =
                PaneContent::new(me, data, bus, flat, (rect.width, rect.height), output.scale);
            let mut spec = spec;
            spec.look = content.look(&caps);
            Some((spec, Box::new(content) as Box<dyn Content>))
        });
        if slide > 0.0 {
            self.handle.animate_popup(
                id,
                Motion {
                    property: "x",
                    to: rect.x,
                    seconds: PREVIEW_IN,
                    delay: 0.0,
                    curve: Curve::OutCubic,
                },
            );
        }
        self.pane_popup = Some(id);
        self.pane_shown = Some(start);
    }

    fn act(&mut self, action: FieldAction) {
        self.edit_serial += 1;
        self.edit.set(Some((self.edit_serial, action)));
    }

    /// Moves the card to where its content wants it, over 90 ms once the keyboard is in the card.
    fn place(&mut self, now: Instant) {
        let (Some(id), true) = (self.popup, self.model.is_open()) else {
            return;
        };
        let wanted = self.target(self.body_height());
        let Some(shown) = self.shown else {
            return;
        };
        let aim = self.follow.map_or(shown, |follow| follow.to);
        if aim != wanted {
            self.follow = Some(Follow {
                from: self.follow.map_or(shown, |follow| follow.at(now).0),
                to: wanted,
                start: now,
            });
        }
        let Some(follow) = self.follow else {
            return;
        };
        let (rect, running) = follow.at(now);
        let rect = Rect::new(rect.x, rect.y.round(), rect.width, rect.height.round());
        if rect != shown {
            if (rect.width, rect.height) != (shown.width, shown.height) {
                self.handle.resize_popup(id, (rect.width, rect.height));
            }
            if rect.y != shown.y {
                self.handle.set_popup_number(id, "y", rect.y);
            }
            self.shown = Some(rect);
        }
        if !running {
            self.follow = None;
        }
        self.follow_pane();
    }

    /// The preview keeps level with the card's top.
    fn follow_pane(&mut self) {
        let (Some(id), Some(card), Some(shown)) = (self.pane_popup, self.shown, self.pane_shown)
        else {
            return;
        };
        let Some(wanted) = self.pane_rect(card) else {
            return;
        };
        if wanted.y != shown.y {
            self.handle.set_popup_number(id, "y", wanted.y);
            self.pane_shown = Some(Rect::new(shown.x, wanted.y, shown.width, shown.height));
        }
    }

    /// When the plugin next needs a turn without anything arriving.
    pub fn next_due(&self) -> Option<Instant> {
        let moving = self.follow.map(|_| self.now + Duration::from_millis(16));
        let effect = self.effect.map(|(_, due)| due);
        [
            self.model.next_due(),
            moving,
            effect,
            self.tip.next_due(),
            self.preview.next_due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The hooks that say what became of the popup.
    pub fn hooks(core: &Rc<RefCell<Core>>) -> Hooks {
        let (early, generation) = core.try_borrow().map_or_else(
            |_| (None, 0),
            |core| (Some(Arc::clone(&core.early)), core.generation),
        );
        let given = early.clone();
        let core = Rc::clone(core);
        Hooks {
            on_keyboard: given
                .map(|early| Rc::new(move || early.keyboard_given(generation)) as Rc<dyn Fn()>),
            on_dismiss: Some(Rc::new(move || {
                if let Ok(mut core) = core.try_borrow_mut() {
                    core.dismissed();
                }
            })),
            on_close: early.map(|early| Rc::new(move || early.end_of(generation)) as Rc<dyn Fn()>),
            ..Hooks::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_config::schema::Previews;
    use serde_json::json;

    /// The section as `bingux.toml` holds it, read the way the configuration reads it.
    fn section(value: serde_json::Value) -> Previews {
        serde_json::from_value(value).expect("a previews section")
    }

    #[test]
    fn the_previews_section_gives_the_card_its_switches_and_the_size_limit() {
        let defaults = PreviewPrefs::of(&Previews::default());
        assert_eq!(
            defaults,
            PreviewPrefs {
                enabled: true,
                prewarm: true,
                max_bytes: 20_000_000
            }
        );
        let set = PreviewPrefs::of(&section(
            json!({"enabled": false, "prewarm": false, "max_megabytes": 5}),
        ));
        assert_eq!(
            set,
            PreviewPrefs {
                enabled: false,
                prewarm: false,
                max_bytes: 5_000_000
            }
        );
    }

    #[test]
    fn the_size_limit_is_held_to_one_to_twenty_megabytes_as_the_worker_holds_it() {
        let limit = |megabytes: i64| {
            PreviewPrefs::of(&section(json!({"max_megabytes": megabytes}))).max_bytes
        };
        assert_eq!(limit(1), 1_000_000);
        assert_eq!(limit(0), 1_000_000, "at least a megabyte");
        assert_eq!(limit(-4), 1_000_000);
        assert_eq!(limit(20), 20_000_000);
        assert_eq!(limit(200), 20_000_000, "the worker's own cap");
    }

    #[test]
    fn files_are_prepared_in_advance_only_when_asked_for_and_small_enough() {
        let directory = tempfile::tempdir().expect("a directory");
        let (small, large, gone) = (
            directory.path().join("small.txt"),
            directory.path().join("large.txt"),
            directory.path().join("gone.txt"),
        );
        std::fs::write(&small, vec![b'a'; 1_000]).expect("a file");
        std::fs::File::create(&large)
            .and_then(|file| file.set_len(1_000_001))
            .expect("a large file");
        let names = |paths: &[&std::path::PathBuf]| -> Vec<String> {
            paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect()
        };
        let prefs = PreviewPrefs::of(&section(json!({"max_megabytes": 1})));
        assert_eq!(
            prefs.prewarm(names(&[&small, &large, &gone])),
            names(&[&small]),
            "the megabyte limit keeps the large file and the missing one out"
        );
        let off = PreviewPrefs::of(&section(json!({"prewarm": false})));
        assert_eq!(off.prewarm(names(&[&small])), Vec::<String>::new());
    }
}
