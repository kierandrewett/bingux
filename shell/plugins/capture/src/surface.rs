//! The capture tool on the screen: one selector card over each output, the toolbar and its close button on the active one.
//!
//! [`Core`] is the one place the tool, the cards and the preferences file meet. A pointer or key reaches the method of its name, and each
//! ends in [`Core::publish`], which gives every face its view of the tool. The selector over an output is a free card the size of the
//! output that takes the pointer (a press draws, moves or resizes the region); the toolbar is a free card that takes the keyboard and
//! moves and grows as its pages swap, and its close button is a card of its own over the toolbar's top right corner.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, chrome_look, menu_look, menu_tokens};
use bingux_shell_host::{
    Attach, Button, Caps, Chores, Content, Cursor, Damage, Frame, Handle, Input, Modifiers, Motion,
    OutputCache, OutputInfo, PopupId, PopupSpec, Rect, TouchPhase, Waker,
};
use bingux_ui::desktop::{
    AnchorRect, CaptureDrag, CaptureGuideView, CaptureKind, CaptureOptionsView, CaptureOverlayView,
    CapturePages, CaptureRect, CaptureTarget, CaptureToolbarActions, CaptureToolbarView,
    CaptureWindowView, capture_close_button, capture_guide, capture_overlay,
    capture_settings_height, capture_toolbar, desktop_scope, flat_desktop_scope,
};
use bingux_ui::embed::view::{EventHandler, IntoElement};
use bingux_ui::embed::{Appearance, Shared};
use bingux_ui::style::DeskMotion;

use crate::layout::{self, Card, Tween};
use crate::options::{Kind, Options, Target};
use crate::region::{Handle as RegionHandle, Region};
use crate::state::{Escape, Press, State};
use crate::store::Store;
use crate::tip::Tip;
use crate::tool::{Capabilities, Pointer, Screen, TakeRequest, Tool, Window};
use crate::worker::{Event, Found, Frozen, Job, Worker};

/// What the selector says at its top while the picture of the desktop could not be frozen: the QML's line (`CaptureTool.qml:454-455`)
/// with the reason.
pub fn live_preview(reason: &str) -> String {
    if reason.is_empty() {
        "Live preview".to_owned()
    } else {
        format!("Live preview · {reason}")
    }
}

/// What the exports refuse with while a capture is under way (`CaptureTool.qml`: `beginInteractiveRequest`, the IPC's `show`, and
/// `configureOptions`).
pub const BUSY: &str = "A capture is already in progress";
/// What `configure` and `open_options` refuse with then.
pub const NO_CHANGE: &str = "Cannot change options during capture";
/// What `show`, `configure` and `take` refuse the window target with when the recorder cannot capture windows.
pub const NO_WINDOW: &str = "Window capture is unavailable";

/// The bar's height, which the shade leaves clear (`Theme.barHeight`).
const BAR: f64 = 32.0;

/// The close button's size and how far it overhangs the toolbar's corner (`CaptureTool.qml:1135-1145`).
const CLOSE: f64 = 32.0;

/// What the plugin outside the cards is told.
pub trait Outside {
    /// The selector came (`true`) or went.
    fn panel(&self, open: bool);
    /// A capture was asked for.
    fn take(&self, request: &TakeRequest);
    /// The capture's phase changed: the status as JSON, for the bar's recording indicator.
    fn phase(&self, status: &str);
    /// A problem worth a log line.
    fn warn(&self, text: &str);
}

/// The settings page the pages are cut for, as `Options` states them.
fn options_view(tool: &Tool) -> CaptureOptionsView {
    let o = &tool.options;
    let text = |key: &str| o.get(key).unwrap_or_default();
    CaptureOptionsView {
        video: tool.kind() == Kind::Recording,
        audio_available: tool.capabilities.audio,
        audio: text("audio"),
        cursor: o.cursor,
        copy: o.copy,
        delay: text("delay"),
        format: text("format"),
        quality: text("quality"),
        directory: text("directory"),
        fps: text("fps"),
        max_height: text("maxHeight"),
        encoder: text("encoder"),
        advanced: tool.advanced(),
    }
}

fn ui_target(target: Target) -> CaptureTarget {
    match target {
        Target::Region => CaptureTarget::Region,
        Target::Screen => CaptureTarget::Screen,
        Target::Window => CaptureTarget::Window,
    }
}

fn target_of(target: CaptureTarget) -> &'static str {
    match target {
        CaptureTarget::Region => "region",
        CaptureTarget::Screen => "screen",
        CaptureTarget::Window => "window",
    }
}

/// The three numbers that move the toolbar between its pages.
struct Pages {
    settings: Tween,
    resize: Tween,
    height: Tween,
}

/// The toolbar's cards while the tool is open.
struct Bar {
    /// The index of the output they are on.
    output: usize,
    card: PopupId,
    close: PopupId,
    face: Shared<CaptureToolbarView>,
    /// Where the card is now, in the output's own pixels.
    at: Cell<Card>,
}

/// A selector card over one output.
struct Overlay {
    card: PopupId,
    face: Shared<CaptureOverlayView>,
}

/// What the worker has said of the capture that is running or was last made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// Seconds left before the capture.
    pub countdown: u32,
    /// When the recording began, in seconds since the epoch.
    pub started: f64,
    /// What a recording is of.
    pub target: String,
    /// The recorded region on the layout.
    pub region: Option<Region>,
    /// The file the last capture was saved as.
    pub saved: String,
    /// What the last capture said at its end.
    pub message: String,
}

/// A request of the portal backend (`requestInteractive`, `requestDesktop`) and what became of it.
#[derive(Clone, Debug)]
struct RequestEntry {
    id: String,
    state: &'static str,
    path: String,
    message: String,
    updated: Instant,
}

/// The toolbar's top left and the press that grabbed it.
type Grab = ((f64, f64), (f64, f64));

/// How long a finished request is kept, and how many besides the active one (`pruneRequests`).
const REQUEST_KEPT: std::time::Duration = std::time::Duration::from_secs(600);
const REQUESTS_KEPT: usize = 15;

/// The longest the selector is held back for its pictures: a picture that has not landed by then is not waited for.
const VEIL_LIMIT: std::time::Duration = std::time::Duration::from_millis(750);

/// What holds the selector back while the frozen pictures are read, until all of them are on their cards (`Image` loaded the
/// file before the QML's window was shown, so the picture was there on its first frame).
struct Veil {
    /// When the cards were opened: the time they are held back from, whether or not any card is ticked after it.
    since: Instant,
    /// Per output, whether its card has its picture, or has none to wait for.
    whole: Vec<bool>,
}

impl Veil {
    /// Whether the cards have been held back for as long as they may be.
    fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= VEIL_LIMIT
    }
}

/// The tool: model, cards and files.
pub struct Core {
    handle: Handle,
    tool: RefCell<Tool>,
    /// The outputs, read when the selector opens and again after the compositor says they changed.
    outputs: OutputCache,
    caps: Box<dyn Fn() -> Caps>,
    windows: Box<dyn Fn() -> Vec<Window>>,
    outside: Box<dyn Outside>,
    worker: Box<dyn Worker>,
    /// The program that owns the clipboard for an image, for the worker's request.
    clipboard: Option<String>,
    /// The thread that writes the preferences and removes pictures.
    chores: Chores,
    store: Option<Store>,
    /// The running capture, and the pictures it was given.
    job: RefCell<Option<Box<dyn Job>>>,
    /// What the worker last said: the countdown, when the recording began and where, the file it saved.
    progress: RefCell<Progress>,
    /// The requests of the portal backend, and the one that runs.
    requests: RefCell<Vec<RequestEntry>>,
    active_request: RefCell<String>,
    /// The frozen pictures the selector shows.
    frozen: RefCell<Frozen>,
    /// The frozen pictures the running capture was given: they go when it ends.
    held: RefCell<Frozen>,
    /// Which request for the pictures is the latest: an older answer is dropped.
    preparing: Cell<u64>,
    overlays: RefCell<Vec<Overlay>>,
    /// The guide cards of a region that is being recorded, one over each output.
    guides: RefCell<Vec<PopupId>>,
    bar: RefCell<Option<Bar>>,
    pages: RefCell<Pages>,
    /// Where a drag left the toolbar (`movedX`, `movedY`), kept while the plugin runs.
    moved: Cell<Option<(f64, f64)>>,
    /// The toolbar's top left and the press that grabbed it, while it is dragged.
    grab: Cell<Option<Grab>>,
    /// Whether the toolbar is dimmed: a press is held on the region.
    dimmed: Cell<bool>,
    /// The time of the last frame the toolbar was given.
    frame: Cell<Instant>,
    /// Whether the last frame of the pages was still moving: the frame after it writes the end.
    settling: Cell<bool>,
    waker: RefCell<Option<Waker>>,
    /// The toolbar's tooltip, and whether its tree draws the flat palette.
    tip: RefCell<Tip>,
    flat: Shared<bool>,
    /// How many times the tool was asked to open, for the status.
    activations: Cell<u64>,
    /// The folder chooser that is up, by the number of its request. An answer of any other number is of a chooser the selector it was
    /// asked by has left behind.
    picking_folder: Cell<Option<u64>>,
    /// How many choosers were asked for.
    choosers: Cell<u64>,
    /// The selector's cards are made and kept invisible until their pictures have landed.
    veil: RefCell<Option<Veil>>,
    /// Which set of cards is the latest: a card of an earlier set does not lift the veil of this one.
    cards: Cell<u64>,
}

impl Core {
    /// A tool over `tool`, drawn on cards of `handle`'s shell.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        handle: Handle,
        tool: Tool,
        store: Option<Store>,
        outputs: Box<dyn Fn() -> Vec<OutputInfo>>,
        caps: Box<dyn Fn() -> Caps>,
        windows: Box<dyn Fn() -> Vec<Window>>,
        outside: Box<dyn Outside>,
        worker: Box<dyn Worker>,
        clipboard: Option<String>,
        chores: Chores,
    ) -> Rc<Self> {
        let now = Instant::now();
        let height = f64::from(capture_settings_height(&options_view(&tool)));
        Rc::new(Self {
            handle,
            tool: RefCell::new(tool),
            outputs: OutputCache::new(outputs),
            caps,
            windows,
            outside,
            worker,
            clipboard,
            chores,
            store,
            job: RefCell::new(None),
            progress: RefCell::new(Progress::default()),
            requests: RefCell::new(Vec::new()),
            active_request: RefCell::new(String::new()),
            frozen: RefCell::new(Frozen::default()),
            held: RefCell::new(Frozen::default()),
            preparing: Cell::new(0),
            overlays: RefCell::new(Vec::new()),
            guides: RefCell::new(Vec::new()),
            bar: RefCell::new(None),
            pages: RefCell::new(Pages {
                settings: Tween::at(0.0, now),
                resize: Tween::at(0.0, now),
                height: Tween::at(height, now),
            }),
            moved: Cell::new(None),
            grab: Cell::new(None),
            dimmed: Cell::new(false),
            frame: Cell::new(now),
            settling: Cell::new(false),
            waker: RefCell::new(None),
            tip: RefCell::new(Tip::default()),
            flat: Shared::new(false),
            activations: Cell::new(0),
            picking_folder: Cell::new(None),
            choosers: Cell::new(0),
            veil: RefCell::new(None),
            cards: Cell::new(0),
        })
    }

    /// The time the tool works by for what a frame does not time: the delay of a tooltip.
    pub fn clock(&self) -> Instant {
        Instant::now()
    }

    /// The tool, for the status and the tests.
    pub fn tool(&self) -> std::cell::Ref<'_, Tool> {
        self.tool.borrow()
    }

    /// Whether the selector is up.
    pub fn is_open(&self) -> bool {
        self.tool.borrow().opened()
    }

    /// How many times it was asked to open.
    pub fn activations(&self) -> u64 {
        self.activations.get()
    }

    /// The toolbar's card on the output now, in global logical pixels.
    pub fn card_rect(&self) -> Option<Rect> {
        let bar = self.bar.borrow();
        let bar = bar.as_ref()?;
        let outputs = self.outputs_in_order();
        let output = outputs.get(bar.output)?;
        let at = bar.at.get();
        Some(Rect::new(
            output.x + at.x,
            output.y + at.y,
            at.width,
            at.height,
        ))
    }

    /// The enabled outputs, the primary one first: the order the selector numbers them in.
    fn outputs_in_order(&self) -> Vec<OutputInfo> {
        let mut outputs: Vec<OutputInfo> = self
            .outputs
            .get()
            .iter()
            .filter(|output| output.enabled)
            .cloned()
            .collect();
        outputs.sort_by_key(|output| !output.primary);
        outputs
    }

    /// Says the compositor's outputs changed: the next look at them reads the compositor again.
    pub fn outputs_changed(&self) {
        self.outputs.stale();
    }

    fn reduced(&self) -> bool {
        let caps = (self.caps)();
        caps.reduced_motion || !caps.program
    }

    fn wake(&self) {
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }

    /// The shortcut: stop, cancel, close or open, as the phase asks (`open`).
    pub fn shortcut(self: &Rc<Self>) {
        let press = self.tool.borrow().shortcut();
        match press {
            Press::Open => self.open(),
            Press::Close => self.close(),
            // A recording is finished and saved, a countdown or a capture that is starting is cancelled: the worker is told the same.
            Press::Stop | Press::Cancel => self.stop(None),
        }
    }

    /// Opens the selector over every output with the toolbar on the first, once the desktop's picture is frozen. Nothing happens when it
    /// is up, the picture is being taken or a capture is under way: a selector that opens over a recording would end its stop control
    /// and a second capture would leave the first with no handle to stop it.
    pub fn open(self: &Rc<Self>) {
        if self.is_open() || self.tool.borrow().state() == State::Preparing || self.under_way() {
            return;
        }
        // The outputs are read once now, and the selector works from them until the compositor says they changed.
        self.outputs.stale();
        let outputs = self.outputs_in_order();
        if outputs.is_empty() {
            self.outside
                .warn("capture: there is no output to open the selector on");
            self.finish_request("error", "", "There is no output to capture");
            return;
        }
        self.activations.set(self.activations.get() + 1);
        {
            let mut tool = self.tool.borrow_mut();
            tool.set_screens(
                outputs
                    .iter()
                    .map(|output| Screen {
                        name: output.connector.clone(),
                        x: output.x,
                        y: output.y,
                        width: output.width,
                        height: output.height,
                    })
                    .collect(),
            );
            tool.begin_prepare();
        }
        let generation = self.preparing.get() + 1;
        self.preparing.set(generation);
        if self.tool.borrow().capabilities.ready {
            self.request_preview(generation);
        } else {
            let core = Rc::downgrade(self);
            self.worker.capabilities(Box::new(move |found| {
                if let Some(core) = core.upgrade() {
                    core.found(&found, Some(generation));
                }
            }));
        }
    }

    /// Asks the worker what it can capture, for the toolbar's buttons.
    pub fn refresh_capabilities(self: &Rc<Self>) {
        let core = Rc::downgrade(self);
        self.worker.capabilities(Box::new(move |found| {
            if let Some(core) = core.upgrade() {
                core.found(&found, None);
            }
        }));
    }

    /// The worker said what it can capture. With a `generation` the selector was waiting for it.
    fn found(self: &Rc<Self>, found: &Found, generation: Option<u64>) {
        {
            let mut tool = self.tool.borrow_mut();
            tool.capabilities = Capabilities {
                ready: found.ready,
                window: found.window,
                window_picker: found.window,
                audio: found.audio,
                clean_stop: found.clean_stop,
            };
        }
        match generation {
            Some(generation) if generation == self.preparing.get() => {
                if found.ready {
                    self.request_preview(generation);
                } else {
                    self.finish_open(Frozen {
                        warning: found.reason.clone(),
                        ..Frozen::default()
                    });
                }
            }
            _ => self.publish(),
        }
    }

    fn request_preview(self: &Rc<Self>, generation: u64) {
        let screens = self.tool.borrow().screens().to_vec();
        let core = Rc::downgrade(self);
        self.worker.preview(
            &screens,
            Box::new(move |frozen| {
                let Some(core) = core.upgrade() else {
                    remove(&frozen);
                    return;
                };
                if generation != core.preparing.get()
                    || core.tool.borrow().state() != State::Preparing
                {
                    // The selector was closed while the pictures were taken.
                    core.remove_later(frozen);
                    return;
                }
                core.finish_open(frozen);
            }),
        );
    }

    /// The pictures are taken, or cannot be: the selector comes up over them, or over the live desktop with the reason.
    fn finish_open(self: &Rc<Self>, frozen: Frozen) {
        let outputs = self.outputs_in_order();
        {
            let mut tool = self.tool.borrow_mut();
            tool.open();
            tool.set_windows((self.windows)());
            if frozen.token.is_empty() {
                tool.set_message(live_preview(&frozen.warning));
            }
        }
        *self.frozen.borrow_mut() = frozen;
        let now = self.clock();
        {
            let mut pages = self.pages.borrow_mut();
            pages.settings = Tween::at(0.0, now);
            pages.resize = Tween::at(0.0, now);
        }
        self.open_cards(&outputs);
        self.outside.panel(true);
        // The settings page was asked for while the pictures were taken: the page comes in as it does when it is asked for on a
        // selector that is up.
        if self.tool.borrow().options_open() {
            self.aim();
        }
        self.publish();
    }

    /// The selector card over each output and the toolbar on the active one. Over a frozen picture they stay invisible until every
    /// card has its picture (`card_tick`), so the picture is on the first frame the user sees.
    fn open_cards(self: &Rc<Self>, outputs: &[OutputInfo]) {
        let set = self.cards.get() + 1;
        self.cards.set(set);
        let mut overlays = Vec::new();
        let mut whole = Vec::new();
        for (index, output) in outputs.iter().enumerate() {
            let (overlay, pictured) = self.open_overlay(index, output, set);
            overlays.push(overlay);
            whole.push(!pictured);
        }
        *self.overlays.borrow_mut() = overlays;
        self.open_bar(outputs);
        if whole.iter().all(|whole| *whole) {
            return;
        }
        *self.veil.borrow_mut() = Some(Veil {
            since: self.clock(),
            whole,
        });
        for overlay in self.overlays.borrow().iter() {
            self.handle.set_popup_number(overlay.card, "opacity", 0.0);
        }
        if let Some(bar) = self.bar.borrow().as_ref() {
            self.handle.set_popup_number(bar.card, "opacity", 0.0);
            self.handle.set_popup_number(bar.close, "opacity", 0.0);
        }
    }

    /// A selector card was ticked. `whole` is whether its tree and its picture are in it; the cards are shown when all are, or
    /// when the pictures have been waited for long enough.
    fn card_tick(&self, set: u64, index: usize, whole: bool, now: Instant) {
        if set != self.cards.get() {
            return;
        }
        {
            let mut veil = self.veil.borrow_mut();
            let Some(veil) = veil.as_mut() else {
                return;
            };
            if let Some(slot) = veil.whole.get_mut(index) {
                *slot |= whole;
            }
            if !veil.whole.iter().all(|whole| *whole) && !veil.expired(now) {
                return;
            }
        }
        self.lift_veil();
    }

    /// A card or the toolbar was ticked at `now`: the cards are shown if the pictures have been waited for long enough, whether or
    /// not any card heard that its picture landed.
    pub fn veil_check(&self, now: Instant) {
        let expired = self
            .veil
            .borrow()
            .as_ref()
            .is_some_and(|veil| veil.expired(now));
        if expired {
            self.lift_veil();
        }
    }

    /// When the veil gives up waiting for the pictures, counted from the moment the cards were opened.
    pub fn veil_deadline(&self) -> Option<Instant> {
        self.veil
            .borrow()
            .as_ref()
            .map(|veil| veil.since + VEIL_LIMIT)
    }

    /// Shows the cards that were held back.
    fn lift_veil(&self) {
        if self.veil.borrow_mut().take().is_none() {
            return;
        }
        for overlay in self.overlays.borrow().iter() {
            self.handle.set_popup_number(overlay.card, "opacity", 1.0);
        }
        if let Some(bar) = self.bar.borrow().as_ref() {
            // A press that came before the cards showed has dimmed the toolbar: it stays dim.
            let to = if self.dimmed.get() { 0.25 } else { 1.0 };
            self.handle.set_popup_number(bar.card, "opacity", to);
            self.handle.set_popup_number(bar.close, "opacity", to);
        }
    }

    /// Closes the selector and the toolbar.
    pub fn close(&self) {
        let was_open = self.tool.borrow().opened() || !self.overlays.borrow().is_empty();
        // A picture that is still being taken is not wanted any more.
        self.preparing.set(self.preparing.get() + 1);
        self.tool.borrow_mut().close();
        self.remove_later(std::mem::take(&mut *self.frozen.borrow_mut()));
        if !self.tool.borrow().state().busy() {
            self.finish_request("cancelled", "", "");
        }
        self.drop_cards();
        // A chooser that is still up belongs to a selector that is gone: asking again must ask again.
        self.picking_folder.set(None);
        if was_open {
            self.outside.panel(false);
        }
    }

    /// Takes the selector's cards and the toolbar down, with what a press on them was doing.
    fn drop_cards(&self) {
        *self.veil.borrow_mut() = None;
        for overlay in self.overlays.borrow_mut().drain(..) {
            self.handle.close_popup(overlay.card);
        }
        if let Some(bar) = self.bar.borrow_mut().take() {
            self.handle.close_popup(bar.card);
            self.handle.close_popup(bar.close);
        }
        self.dimmed.set(false);
        self.grab.set(None);
        self.tip.borrow_mut().clear(&self.handle);
    }

    fn appearance(&self) -> Appearance {
        let caps = (self.caps)();
        let mut appearance = Appearance::default();
        appearance.reduced_motion |= caps.reduced_motion || !caps.program;
        appearance
    }

    /// The selector card over `output`, and whether it has a frozen picture to wait for. `set` is the set of cards it is of.
    fn open_overlay(
        self: &Rc<Self>,
        index: usize,
        output: &OutputInfo,
        set: u64,
    ) -> (Overlay, bool) {
        let rect = Rect::new(output.x, output.y, output.width, output.height);
        let mut spec = PopupSpec::new("bingux-capture", rect, (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.free = true;
        spec.keyboard = false;
        spec.grab = false;
        spec.close_on_escape = false;
        let view = self.overlay_view(index);
        let pictured = view.picture.is_some();
        let face = Shared::new(view);
        let reader = face.clone();
        let flat = !(self.caps)().program;
        let (width, height) = (output.width as f32, output.height as f32);
        let mut root = EmbedContent::new(
            move || {
                let view = reader.use_value();
                let overlay = capture_overlay(view);
                if flat {
                    flat_desktop_scope(overlay).into_element()
                } else {
                    desktop_scope(overlay).into_element()
                }
            },
            (width, height),
            output.scale,
            self.appearance(),
        );
        // The selector is a bare layer: no corners, no outline, no blur.
        root.follow_look(|_, _| bingux_shell_host::Look::default());
        spec.look = root.look(&(self.caps)());
        let content = OverlayContent {
            inner: root,
            core: Rc::clone(self),
            screen: index,
            at: None,
            set,
            waiting: pictured,
        };
        let card = self.handle.open_popup(spec, Box::new(content));
        (Overlay { card, face }, pictured)
    }

    /// The toolbar and its close button on `outputs[output]`.
    fn open_bar(self: &Rc<Self>, outputs: &[OutputInfo]) {
        let index = self
            .tool
            .borrow()
            .active()
            .min(outputs.len().saturating_sub(1));
        let Some(output) = outputs.get(index) else {
            return;
        };
        let now = self.clock();
        let (card, ..) = self.geometry(output, now);
        let rect = Rect::new(
            output.x + card.x,
            output.y + card.y,
            card.width,
            card.height,
        );
        let mut spec = PopupSpec::new("bingux-capture-controls", rect, (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.free = true;
        spec.keyboard = true;
        spec.grab = false;
        spec.close_on_escape = false;
        let face = Shared::new(self.toolbar_view(output, now));
        let reader = face.clone();
        let flat = !(self.caps)().program;
        self.flat.set(flat);
        let core = Rc::clone(self);
        let (width, height) = (rect.width as f32, rect.height as f32);
        let mut root = EmbedContent::new(
            move || {
                let view = reader.use_value();
                let toolbar = capture_toolbar(view, core.actions());
                if flat {
                    flat_desktop_scope(toolbar).into_element()
                } else {
                    desktop_scope(toolbar).into_element()
                }
            },
            (width, height),
            output.scale,
            self.appearance(),
        );
        root.follow_look(menu_look);
        spec.look = root.look(&(self.caps)());
        let content = BarContent {
            inner: root,
            core: Rc::clone(self),
        };
        let card_id = self.handle.open_popup(spec, Box::new(content));

        // The close button: 32 px, centred on the card's top right corner.
        let close_rect = close_rect(output, &card);
        let mut close_spec = PopupSpec::new("bingux-capture-close", close_rect, (CLOSE, CLOSE));
        close_spec.rect = Some(close_rect);
        close_spec.free = true;
        close_spec.keyboard = false;
        close_spec.grab = false;
        close_spec.close_on_escape = false;
        let core = Rc::clone(self);
        let mut button = EmbedContent::new(
            move || {
                let button = capture_close_button(
                    EventHandler::new({
                        let core = Rc::clone(&core);
                        move |()| core.close()
                    }),
                    EventHandler::new({
                        let core = Rc::clone(&core);
                        move |hover: Option<(AnchorRect, String)>| {
                            core.tip_hover(hover, TipFrom::Close)
                        }
                    }),
                );
                if flat {
                    flat_desktop_scope(button).into_element()
                } else {
                    desktop_scope(button).into_element()
                }
            },
            (CLOSE as f32, CLOSE as f32),
            output.scale,
            self.appearance(),
        );
        button.follow_look(|appearance, caps| {
            let tokens = menu_tokens(appearance, caps);
            let mut chrome = bingux_ui::desktop::PopupChrome::of(&tokens);
            chrome.radius = (CLOSE / 2.0) as f32;
            chrome.shadows.clear();
            chrome.blur = false;
            chrome_look(&chrome)
        });
        close_spec.look = button.look(&(self.caps)());
        let close_id = self.handle.open_popup(
            close_spec,
            Box::new(PlainContent {
                inner: button,
                keys: Some(CloseKeys {
                    core: Rc::downgrade(self),
                }),
            }),
        );
        *self.bar.borrow_mut() = Some(Bar {
            output: index,
            card: card_id,
            close: close_id,
            face,
            at: Cell::new(card),
        });
    }

    /// The card and where each page is, on `output` at `now`.
    fn geometry(&self, output: &OutputInfo, now: Instant) -> (Card, (f64, f64), (f64, f64)) {
        let pages = self.pages.borrow();
        layout::place(
            (output.width, output.height),
            self.moved.get(),
            pages.resize.value(now),
            layout::settings_height(pages.height.value(now), output.height),
        )
    }

    fn pages_view(&self, output: &OutputInfo, now: Instant) -> CapturePages {
        let (card, compact, options) = self.geometry(output, now);
        let pages = self.pages.borrow();
        CapturePages {
            progress: pages.settings.value(now) as f32,
            compact_at: (compact.0 as f32, compact.1 as f32),
            options_at: (options.0 as f32, options.1 as f32),
            options_height: layout::settings_height(pages.height.value(now), output.height) as f32,
            card: (card.width as f32, card.height as f32),
        }
    }

    fn toolbar_view(&self, output: &OutputInfo, now: Instant) -> CaptureToolbarView {
        let tool = self.tool.borrow();
        CaptureToolbarView {
            target: ui_target(tool.target()),
            kind: match tool.kind() {
                Kind::Screenshot => CaptureKind::Screenshot,
                Kind::Recording => CaptureKind::Recording,
            },
            window_enabled: tool.window_enabled(),
            kind_enabled: tool.kind_enabled(),
            ready: tool.capabilities.ready,
            shutter_enabled: tool.shutter_enabled(),
            cursor: tool.options.cursor,
            pages: self.pages_view(output, now),
            options: options_view(&tool),
        }
    }

    /// The bar's room on output `index`: the shade starts under it on a renderer that blurs, where the reference's bar is not dimmed.
    fn bar_room(&self, index: usize) -> f32 {
        let has_bar = self
            .outputs_in_order()
            .get(index)
            .is_some_and(|output| output.primary);
        if has_bar && (self.caps)().program {
            BAR as f32
        } else {
            0.0
        }
    }

    fn overlay_view(&self, index: usize) -> CaptureOverlayView {
        let tool = self.tool.borrow();
        let Some(screen) = tool.screens().get(index) else {
            return CaptureOverlayView {
                size: (0.0, 0.0),
                active: false,
                target: ui_target(tool.target()),
                region: CaptureRect::default(),
                window: None,
                top: 0.0,
                message: String::new(),
                handle: None,
                picture: None,
            };
        };
        let active = tool.active() == index;
        let region = tool
            .region()
            .filter(|_| active)
            .map_or_else(CaptureRect::default, |r| {
                CaptureRect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32)
            });
        // The chosen window, cut to this output (`captureWindowHighlight`).
        let window = (tool.target() == Target::Window && tool.direct_window_picker())
            .then(|| tool.selected_window())
            .flatten()
            .map(|window| {
                let x = (window.x - screen.x).max(0.0);
                let y = (window.y - screen.y).max(0.0);
                let width = ((screen.width).min(window.x + window.width - screen.x) - x).max(0.0);
                let height =
                    ((screen.height).min(window.y + window.height - screen.y) - y).max(0.0);
                CaptureWindowView {
                    rect: CaptureRect::new(x as f32, y as f32, width as f32, height as f32),
                    title: if window.title.is_empty() {
                        window.app_id.clone()
                    } else {
                        window.title.clone()
                    },
                    icon: window.app_id.trim_end_matches(".desktop").to_owned(),
                }
            });
        CaptureOverlayView {
            size: (screen.width as f32, screen.height as f32),
            active,
            target: ui_target(tool.target()),
            region,
            window,
            top: self.bar_room(index),
            message: tool.message().to_owned(),
            handle: active.then(|| tool.hover_handle()).flatten(),
            picture: self
                .frozen
                .borrow()
                .images
                .get(&screen.name)
                .map(|(plain, _)| plain.clone()),
        }
    }

    /// Gives every face the view of the tool now, and moves the toolbar to the output the tool says is active.
    fn publish(self: &Rc<Self>) {
        self.follow_active();
        let now = self.clock();
        let mut woke = false;
        for (index, overlay) in self.overlays.borrow().iter().enumerate() {
            woke |= overlay.face.set(self.overlay_view(index));
        }
        let outputs = self.outputs_in_order();
        if let Some(bar) = self.bar.borrow().as_ref()
            && let Some(output) = outputs.get(bar.output)
        {
            woke |= bar.face.set(self.toolbar_view(output, now));
        }
        self.dim();
        if woke {
            self.wake();
        }
    }

    /// The toolbar follows a press on another output: its cards are made again there.
    fn follow_active(self: &Rc<Self>) {
        let active = self.tool.borrow().active();
        let moved_output = self
            .bar
            .borrow()
            .as_ref()
            .is_some_and(|bar| bar.output != active);
        if !moved_output {
            return;
        }
        if let Some(bar) = self.bar.borrow_mut().take() {
            self.handle.close_popup(bar.card);
            self.handle.close_popup(bar.close);
        }
        let outputs = self.outputs_in_order();
        self.open_bar(&outputs);
    }

    /// The toolbar fades to a quarter while a press is held on the region (`interactionOpacity`, 100 ms).
    fn dim(&self) {
        let dragging = self.tool.borrow().dragging();
        if dragging == self.dimmed.get() {
            return;
        }
        self.dimmed.set(dragging);
        let bar = self.bar.borrow();
        let Some(bar) = bar.as_ref() else {
            return;
        };
        let ms = if self.reduced() {
            0
        } else {
            DeskMotion::CaptureMarker.ms()
        };
        let motion = |to: f64| Motion {
            property: "opacity",
            to,
            seconds: ms as f64 / 1000.0,
            delay: 0.0,
            curve: bingux_shell_host::Curve::OutCubic,
        };
        let to = if dragging { 0.25 } else { 1.0 };
        self.handle.animate_popup(bar.card, motion(to));
        self.handle.animate_popup(bar.close, motion(to));
    }

    /// Moves the pages' tweens to where the tool's state sends them (`optionsOpen`, the page's height).
    fn aim(&self) {
        let (open, target_height) = {
            let tool = self.tool.borrow();
            (
                tool.options_open(),
                f64::from(capture_settings_height(&options_view(&tool))),
            )
        };
        let reduced = self.reduced();
        let page = if reduced {
            0
        } else {
            DeskMotion::CapturePage.ms()
        };
        let resize = if reduced {
            0
        } else {
            DeskMotion::CaptureResize.ms()
        };
        let last = self.frame.get();
        let mut pages = self.pages.borrow_mut();
        pages
            .settings
            .go_at_next_frame(if open { 1.0 } else { 0.0 }, page, last);
        pages
            .resize
            .go_at_next_frame(if open { 1.0 } else { 0.0 }, resize, last);
        pages.height.go_at_next_frame(target_height, resize, last);
        drop(pages);
        self.settling.set(true);
    }

    /// Whether a page or the card's size is still moving at `now`.
    fn animating(&self, now: Instant) -> bool {
        let pages = self.pages.borrow();
        pages.settings.running(now) || pages.resize.running(now) || pages.height.running(now)
    }

    /// One frame of the pages: the faces and the cards follow the three numbers.
    fn step(self: &Rc<Self>, now: Instant) {
        {
            let mut pages = self.pages.borrow_mut();
            pages.settings.begin(now);
            pages.resize.begin(now);
            pages.height.begin(now);
        }
        self.settling.set(self.animating(now));
        let outputs = self.outputs_in_order();
        let bar = self.bar.borrow();
        let Some(bar) = bar.as_ref() else {
            return;
        };
        let Some(output) = outputs.get(bar.output) else {
            return;
        };
        let (card, ..) = self.geometry(output, now);
        let previous = bar.at.replace(card);
        bar.face.set(self.toolbar_view(output, now));
        if previous != card {
            self.handle
                .resize_popup(bar.card, (card.width, card.height));
            self.handle
                .set_popup_number(bar.card, "x", output.x + card.x);
            self.handle
                .set_popup_number(bar.card, "y", output.y + card.y);
            let close = close_rect(output, &card);
            self.handle.set_popup_number(bar.close, "x", close.x);
            self.handle.set_popup_number(bar.close, "y", close.y);
        }
        self.wake();
    }

    /// Whether the pages need a frame: they move, or the frame that ended the move has not been written yet.
    fn needs_step(&self, now: Instant) -> bool {
        self.settling.get() || self.animating(now)
    }

    /// A button of the toolbar or the close button has the pointer (or lost it): the tooltip follows.
    fn tip_hover(&self, hover: Option<(AnchorRect, String)>, from: TipFrom) {
        let at = self.bar.borrow().as_ref().map(|bar| bar.at.get());
        let hover = match (hover, at) {
            (Some((anchor, text)), Some(card)) => {
                let origin = match from {
                    TipFrom::Toolbar => (card.x, card.y),
                    TipFrom::Close => (card.x + card.width - CLOSE / 2.0, card.y - CLOSE / 2.0),
                };
                Some((
                    AnchorRect {
                        x: anchor.x + origin.0 as f32,
                        y: anchor.y + origin.1 as f32,
                        ..anchor
                    },
                    text,
                ))
            }
            _ => None,
        };
        self.tip.borrow_mut().hovered(hover, self.clock());
        self.wake();
    }

    /// The tooltip's turn: opens it when its delay is over, sizes it, and takes it away once it has faded.
    fn pump_tip(&self, now: Instant) {
        let outputs = self.outputs_in_order();
        let output = self
            .bar
            .borrow()
            .as_ref()
            .and_then(|bar| outputs.get(bar.output))
            .map(|o| Rect::new(o.x, o.y, o.width, o.height));
        self.tip
            .borrow_mut()
            .pump(now, &self.handle, output, &self.flat);
    }

    /// What the toolbar's buttons do.
    fn actions(self: &Rc<Self>) -> CaptureToolbarActions {
        let core = |this: &Rc<Self>| Rc::clone(this);
        let (
            target,
            kind,
            shutter,
            cursor,
            settings,
            back,
            option,
            advanced,
            folder,
            reset,
            drag,
            tip,
        ) = (
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
            core(self),
        );
        CaptureToolbarActions {
            on_target: EventHandler::new(move |chosen: CaptureTarget| {
                target.set_option("target", target_of(chosen));
            }),
            on_kind: EventHandler::new(move |chosen: CaptureKind| {
                kind.set_option(
                    "kind",
                    match chosen {
                        CaptureKind::Screenshot => "screenshot",
                        CaptureKind::Recording => "recording",
                    },
                );
            }),
            on_shutter: EventHandler::new(move |()| shutter.take()),
            on_cursor: EventHandler::new(move |()| {
                let next = !cursor.tool.borrow().options.cursor;
                cursor.set_option("cursor", &next.to_string());
            }),
            on_settings: EventHandler::new(move |()| {
                let open = settings.tool.borrow().options_open();
                settings.set_settings(!open);
            }),
            on_back: EventHandler::new(move |()| back.set_settings(false)),
            on_option: EventHandler::new(move |(key, value): (String, String)| {
                option.set_option(&key, &value);
            }),
            on_advanced: EventHandler::new(move |()| {
                advanced.tool.borrow_mut().toggle_advanced();
                advanced.aim();
                advanced.publish();
            }),
            on_folder: EventHandler::new(move |()| folder.choose_folder()),
            on_folder_reset: EventHandler::new(move |()| reset.set_option("directory", "")),
            on_drag: EventHandler::new(move |phase: CaptureDrag| drag.drag(phase)),
            on_tip: EventHandler::new(move |hover: Option<(AnchorRect, String)>| {
                tip.tip_hover(hover, TipFrom::Toolbar)
            }),
        }
    }

    /// A preference changed by the toolbar. A value that is refused leaves everything as it was.
    pub fn set_option(self: &Rc<Self>, key: &str, value: &str) {
        let result = self.tool.borrow_mut().options.set(key, value);
        if let Err(refused) = result {
            self.outside.warn(&format!("capture: {refused}"));
            return;
        }
        self.save();
        self.aim();
        self.publish();
    }

    /// Keeps the preferences: the file is written on the chores' thread, from a copy of what is held now, so the toolbar never waits
    /// for the disk.
    fn save(&self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let options = self.tool.borrow().options.clone();
        self.chores.run(move || {
            store.save(&options).map_err(|error| {
                format!(
                    "capture: the preferences could not be saved in {}: {error}",
                    store.path().display()
                )
            })
        });
    }

    /// Removes the files of frozen pictures on the chores' thread.
    fn remove_later(&self, frozen: Frozen) {
        self.chores.run(move || {
            remove(&frozen);
            Ok(())
        });
    }

    /// The settings toggle, and Escape from the page.
    pub fn set_settings(self: &Rc<Self>, open: bool) {
        // The button under the pointer goes with its page, and takes its tooltip.
        self.tip.borrow_mut().hovered(None, self.clock());
        self.tool.borrow_mut().set_options_open(open);
        self.aim();
        self.publish();
        self.wake();
    }

    /// The shutter, or Return.
    pub fn take(self: &Rc<Self>) {
        let request = self.tool.borrow_mut().take();
        match request {
            Some(request) => {
                self.outside.take(&request);
                self.launch(&request);
                self.close();
                self.phase();
            }
            None => self.publish(),
        }
    }

    /// A press on the selector of output `screen` ended at `(x, y)`. With the window target a click on a window takes the capture
    /// (`onClicked: { root.hoverWindow(...); if (root.selectedWindow) root.take(); }`, `CaptureTool.qml:771-777`).
    fn click(self: &Rc<Self>, screen: usize, x: f64, y: f64) {
        let chosen = self.tool.borrow_mut().click(screen, x, y);
        if chosen {
            self.take();
        } else {
            self.publish();
        }
    }

    /// Starts the worker on a capture. The frozen pictures go with it and are removed when it ends.
    fn launch(self: &Rc<Self>, request: &TakeRequest) {
        let held = std::mem::take(&mut *self.frozen.borrow_mut());
        let body = self.request_json(request, &held);
        *self.held.borrow_mut() = held;
        *self.progress.borrow_mut() = Progress {
            countdown: request.options.delay,
            ..Progress::default()
        };
        let core = Rc::downgrade(self);
        let heard = Box::new(move |event| {
            if let Some(core) = core.upgrade() {
                core.heard(event);
            }
        });
        match self.worker.start(&body, heard) {
            Ok(job) => *self.job.borrow_mut() = Some(job),
            Err(message) => self.heard(Event::Error {
                message,
                partial: String::new(),
            }),
        }
    }

    /// What the worker is asked: the QML worker's `capture` record, with the outputs and the frozen pictures.
    fn request_json(&self, request: &TakeRequest, frozen: &Frozen) -> String {
        let mut options = request.options.clone();
        let requested = !self.active_request.borrow().is_empty();
        if requested {
            // A request of the portal backend is a PNG of a region or a screen that goes nowhere but its file.
            options.cursor = false;
            options.copy = false;
            options.delay = 0;
            options.format = crate::options::Format::Png;
        }
        let o = &options;
        let tool = self.tool.borrow();
        let region = request
            .region
            .map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height}));
        let images: serde_json::Map<String, serde_json::Value> = frozen
            .images
            .iter()
            .map(|(name, (plain, cursor))| {
                (
                    name.clone(),
                    serde_json::json!({"plain": plain, "cursor": cursor}),
                )
            })
            .collect();
        serde_json::json!({
            "kind": o.kind.name(),
            "target": o.target.name(),
            "screen": request.screen,
            "screens": tool.screens().iter().map(|s| serde_json::json!({
                "name": s.name, "x": s.x, "y": s.y, "width": s.width, "height": s.height,
            })).collect::<Vec<_>>(),
            "region": region,
            "window": request.window.and_then(|id| {
                tool.windows()
                    .iter()
                    .find(|window| window.id == id)
                    .map(|window| window.toplevel_id.clone())
            }),
            "frozen": (!frozen.token.is_empty()).then(|| serde_json::json!({"token": frozen.token, "images": images})),
            "cursor": o.cursor,
            "copy": o.copy,
            "delay": o.delay,
            "fps": o.fps,
            "maxHeight": o.max_height,
            "quality": o.quality.name(),
            "audio": o.audio.name(),
            "format": o.format.name(),
            "directory": o.directory,
            "encoder": o.encoder.name(),
            "clipboard": self.clipboard,
            "portal": requested,
        })
        .to_string()
    }

    /// What the worker said of the capture that runs.
    pub fn heard(self: &Rc<Self>, event: Event) {
        {
            let mut tool = self.tool.borrow_mut();
            let mut progress = self.progress.borrow_mut();
            match &event {
                Event::Countdown(seconds) => {
                    tool.set_state(State::Countdown);
                    progress.countdown = *seconds;
                }
                Event::Starting => tool.set_state(State::Starting),
                Event::Recording {
                    started,
                    target,
                    region,
                } => {
                    tool.set_state(State::Recording);
                    progress.started = *started;
                    progress.target.clone_from(target);
                    progress.region = *region;
                }
                Event::Finalizing => tool.set_state(State::Finalizing),
                Event::Saved {
                    path, copied, kind, ..
                } => {
                    tool.set_state(State::Saved);
                    progress.saved.clone_from(path);
                    progress.message = format!(
                        "{}{}",
                        if kind == "recording" {
                            "Recording saved"
                        } else {
                            "Screenshot saved"
                        },
                        if *copied {
                            " · Copied to clipboard"
                        } else {
                            ""
                        }
                    );
                }
                Event::Error { message, partial } => {
                    tool.set_state(State::Error);
                    progress.message.clone_from(message);
                    if !partial.is_empty() {
                        progress.saved.clone_from(partial);
                    }
                }
                Event::Cancelled => {
                    if tool.state() != State::Preparing {
                        tool.set_state(State::Idle);
                    }
                }
            }
        }
        match &event {
            Event::Recording {
                target,
                region: Some(region),
                ..
            } if target == "region" => self.open_guides(*region),
            Event::Finalizing | Event::Saved { .. } | Event::Error { .. } | Event::Cancelled => {
                self.close_guides();
            }
            _ => {}
        }
        match &event {
            Event::Saved { path, .. } => self.finish_request("saved", path, ""),
            Event::Error { message, .. } => self.finish_request("error", "", message),
            Event::Cancelled => self.finish_request("cancelled", "", ""),
            _ => {}
        }
        if event.is_last() {
            self.job.borrow_mut().take();
            self.remove_later(std::mem::take(&mut *self.held.borrow_mut()));
        }
        self.phase();
    }

    /// The guide of a recorded region: a thin shade over every output that leaves the bar clear, and an outline and markers round the
    /// region (`RecordingRegion.qml`). It takes no input and the recording does not have it in its picture.
    fn open_guides(&self, region: Region) {
        self.close_guides();
        let flat = !(self.caps)().program;
        let mut guides = Vec::new();
        for output in self.outputs_in_order() {
            let rect = Rect::new(output.x, output.y, output.width, output.height);
            let mut spec = PopupSpec::new("bingux-capture-guide", rect, (rect.width, rect.height));
            spec.rect = Some(rect);
            spec.free = true;
            spec.keyboard = false;
            spec.grab = false;
            spec.close_on_escape = false;
            spec.input = false;
            let (left, top) = (region.x - output.x, region.y - output.y);
            let (right, bottom) = (left + region.width, top + region.height);
            let (left, top) = (left.clamp(0.0, output.width), top.clamp(0.0, output.height));
            let (right, bottom) = (
                right.clamp(left, output.width),
                bottom.clamp(top, output.height),
            );
            let view = CaptureGuideView {
                size: (output.width as f32, output.height as f32),
                region: CaptureRect::new(
                    left as f32,
                    top as f32,
                    (right - left) as f32,
                    (bottom - top) as f32,
                ),
            };
            let mut root = EmbedContent::new(
                move || {
                    let guide = capture_guide(view.clone());
                    if flat {
                        flat_desktop_scope(guide).into_element()
                    } else {
                        desktop_scope(guide).into_element()
                    }
                },
                (output.width as f32, output.height as f32),
                output.scale,
                self.appearance(),
            );
            root.follow_look(|_, _| bingux_shell_host::Look::default());
            spec.look = root.look(&(self.caps)());
            guides.push(self.handle.open_popup(
                spec,
                Box::new(PlainContent {
                    inner: root,
                    keys: None,
                }),
            ));
        }
        *self.guides.borrow_mut() = guides;
    }

    fn close_guides(&self) {
        for guide in self.guides.borrow_mut().drain(..) {
            self.handle.close_popup(guide);
        }
    }

    /// Moves the keyboard to the close card (the toolbar's Tab went past its last button).
    fn focus_close(&self) {
        if let Some(bar) = self.bar.borrow().as_ref() {
            self.handle.focus_popup(bar.close);
        }
    }

    /// Gives the keyboard back to the toolbar (the close card's Tab went round).
    fn focus_toolbar(&self) {
        if let Some(bar) = self.bar.borrow().as_ref() {
            self.handle.focus_popup(bar.card);
        }
    }

    /// Tells the bar where the capture is.
    fn phase(self: &Rc<Self>) {
        self.outside.phase(&self.status());
        if self.tool.borrow().opened() {
            self.publish();
        }
    }

    /// Stops what is running: a recording is finished and saved, anything before it is cancelled. `hovered_at` is when the pointer
    /// came onto the control that stopped it, in milliseconds since the epoch, so the end of the recording that is the stop can be cut.
    pub fn stop(&self, hovered_at: Option<f64>) {
        if let Some(job) = self.job.borrow().as_ref() {
            job.stop(hovered_at);
        }
    }

    fn busy(&self) -> bool {
        let tool = self.tool.borrow();
        tool.state().busy() || tool.opened() || tool.state() == State::Preparing
    }

    fn prune_requests(&self) {
        let mut requests = self.requests.borrow_mut();
        let active = self.active_request.borrow().clone();
        let now = Instant::now();
        let mut finished: Vec<RequestEntry> = requests
            .iter()
            .filter(|entry| entry.id != active && now.duration_since(entry.updated) <= REQUEST_KEPT)
            .cloned()
            .collect();
        finished.sort_by_key(|entry| std::cmp::Reverse(entry.updated));
        finished.truncate(REQUESTS_KEPT);
        requests
            .retain(|entry| entry.id == active || finished.iter().any(|kept| kept.id == entry.id));
    }

    /// Why a request ID cannot be used, or nothing (`requestIdError`).
    fn request_id_error(&self, id: &str) -> Option<&'static str> {
        let valid = (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !valid {
            return Some("Invalid request ID");
        }
        self.prune_requests();
        self.requests
            .borrow()
            .iter()
            .any(|entry| entry.id == id)
            .then_some("Request ID already used")
    }

    fn remember_request(&self, id: &str, state: &'static str, path: &str, message: &str) {
        {
            let mut requests = self.requests.borrow_mut();
            requests.retain(|entry| entry.id != id);
            requests.push(RequestEntry {
                id: id.to_owned(),
                state,
                path: path.to_owned(),
                message: message.to_owned(),
                updated: Instant::now(),
            });
        }
        self.prune_requests();
    }

    /// The active request ends with `state`, and the tool is as the preferences have it again (`finishRequest`).
    fn finish_request(&self, state: &'static str, path: &str, message: &str) {
        let id = std::mem::take(&mut *self.active_request.borrow_mut());
        if id.is_empty() {
            return;
        }
        self.tool.borrow_mut().set_requesting(false);
        self.remember_request(&id, state, path, message);
    }

    fn answer(error: Option<&str>) -> String {
        match error {
            None => serde_json::json!({"ok": true}),
            Some(error) => serde_json::json!({"ok": false, "error": error}),
        }
        .to_string()
    }

    /// `requestInteractive`: the selector opens as a screenshot of a region or a screen, and what is taken is a PNG for the caller.
    pub fn request_interactive(self: &Rc<Self>, id: &str) -> String {
        if let Some(error) = self.request_id_error(id) {
            return Self::answer(Some(error));
        }
        if self.busy() {
            return Self::answer(Some(BUSY));
        }
        *self.active_request.borrow_mut() = id.to_owned();
        self.remember_request(id, "pending", "", "");
        self.tool.borrow_mut().set_requesting(true);
        self.open();
        Self::answer(None)
    }

    /// `requestDesktop`: every output as one picture, with no selector.
    pub fn request_desktop(self: &Rc<Self>, id: &str) -> String {
        if let Some(error) = self.request_id_error(id) {
            return Self::answer(Some(error));
        }
        if self.busy() {
            return Self::answer(Some(BUSY));
        }
        *self.active_request.borrow_mut() = id.to_owned();
        self.remember_request(id, "pending", "", "");
        self.tool.borrow_mut().set_requesting(true);
        let body = serde_json::json!({
            "kind": "screenshot",
            "target": "screen",
            "screen": "",
            "screens": self.outputs_in_order().iter().map(|o| serde_json::json!({
                "name": o.connector, "x": o.x, "y": o.y, "width": o.width, "height": o.height,
            })).collect::<Vec<_>>(),
            "cursor": false,
            "copy": false,
            "delay": 0,
            "format": "png",
            "portal": true,
        })
        .to_string();
        self.tool.borrow_mut().set_state(State::Starting);
        *self.progress.borrow_mut() = Progress::default();
        let core = Rc::downgrade(self);
        let heard = Box::new(move |event| {
            if let Some(core) = core.upgrade() {
                core.heard(event);
            }
        });
        match self.worker.start(&body, heard) {
            Ok(job) => *self.job.borrow_mut() = Some(job),
            Err(message) => self.heard(Event::Error {
                message,
                partial: String::new(),
            }),
        }
        self.phase();
        Self::answer(None)
    }

    /// `requestResult`.
    pub fn request_result(&self, id: &str) -> String {
        self.prune_requests();
        let requests = self.requests.borrow();
        let entry = requests.iter().find(|entry| entry.id == id);
        serde_json::json!({
            "id": id,
            "state": entry.map_or("unknown", |entry| entry.state),
            "path": entry.map_or("", |entry| entry.path.as_str()),
            "message": entry.map_or("", |entry| entry.message.as_str()),
        })
        .to_string()
    }

    /// `cancelRequest`.
    pub fn request_cancel(self: &Rc<Self>, id: &str) -> String {
        if id.is_empty() || *self.active_request.borrow() != id {
            return Self::answer(Some("Request is not pending"));
        }
        if self.tool.borrow().state().busy() {
            self.stop(None);
        } else {
            self.close();
        }
        Self::answer(None)
    }

    /// The `take` of the QML's IPC: the shutter, on a selector that is up and ready.
    pub fn press_shutter(self: &Rc<Self>) -> String {
        let (opened, ready, busy, window, picker, chosen) = {
            let tool = self.tool.borrow();
            (
                tool.opened(),
                tool.capabilities.ready,
                tool.state().busy(),
                tool.capabilities.window,
                tool.direct_window_picker(),
                tool.selected_window().is_some(),
            )
        };
        let target_window = self.tool.borrow().target() == Target::Window;
        if !opened || !ready || busy {
            return Self::answer(Some("Open the capture selector before taking a capture"));
        }
        if target_window && !window {
            return Self::answer(Some(NO_WINDOW));
        }
        if target_window && picker && !chosen {
            return Self::answer(Some("Select a window first"));
        }
        self.take();
        Self::answer(None)
    }

    /// Asks the file chooser for the folder captures are saved in. The selector and the toolbar are taken down while the chooser is
    /// up and come back with its answer (`visible: root.opened && !root.pickingFolder`, `CaptureTool.qml:663`): both are over
    /// everything, so the chooser would open behind them. A second request while one is up is not made.
    pub fn choose_folder(self: &Rc<Self>) {
        if self.picking_folder.get().is_some() {
            return;
        }
        let request = self.choosers.get() + 1;
        self.choosers.set(request);
        self.picking_folder.set(Some(request));
        self.drop_cards();
        let core = Rc::downgrade(self);
        self.worker.choose_folder(Box::new(move |result| {
            if let Some(core) = core.upgrade() {
                core.picked(request, result);
            }
        }));
    }

    /// The chooser asked for as `request` answered: the cards come back where they were, and the folder is kept. The answer of a
    /// chooser that is not the one up (its selector was closed, and another may have asked since) changes nothing.
    fn picked(self: &Rc<Self>, request: u64, result: Result<Option<String>, String>) {
        if self.picking_folder.get() != Some(request) {
            return;
        }
        self.picking_folder.set(None);
        if self.tool.borrow().opened() && self.overlays.borrow().is_empty() {
            self.open_cards(&self.outputs_in_order());
        }
        match result {
            Ok(Some(path)) => self.set_option("directory", &path),
            Ok(None) => self.publish(),
            Err(message) => {
                self.tool.borrow_mut().set_message(message);
                self.publish();
            }
        }
    }

    /// The toolbar's background was pressed, dragged or let go.
    fn drag(self: &Rc<Self>, phase: CaptureDrag) {
        let outputs = self.outputs_in_order();
        let (index, at) = {
            let bar = self.bar.borrow();
            let Some(bar) = bar.as_ref() else {
                return;
            };
            (bar.output, bar.at.get())
        };
        if outputs.get(index).is_none() {
            return;
        }
        self.tool.borrow_mut().set_button_focus(true);
        match phase {
            CaptureDrag::Start(x, y) => {
                self.grab.set(Some((
                    (at.x, at.y),
                    (at.x + f64::from(x), at.y + f64::from(y)),
                )));
                // The pointer is heard by the selector under the toolbar until the press ends (`drag_to`).
                if let Some(overlay) = self.overlays.borrow().get(index) {
                    self.handle.grab_popup_pointer(overlay.card);
                }
            }
            CaptureDrag::Move(..) => {}
            CaptureDrag::End => self.drag_end(),
        }
    }

    /// The toolbar follows the pointer as the selector under it hears it, on the output of the toolbar. The toolbar's own events
    /// give the pointer's place in the card, and the card is the thing that moves: an event made before the compositor has
    /// moved the card is read against the old place and the card overshoots, so they are not used.
    fn drag_to(self: &Rc<Self>, screen: usize, x: f64, y: f64) {
        let Some((start, origin)) = self.grab.get() else {
            return;
        };
        if self.bar.borrow().as_ref().map(|bar| bar.output) != Some(screen) {
            return;
        }
        self.moved
            .set(Some((start.0 + x - origin.0, start.1 + y - origin.1)));
        self.step(self.clock());
    }

    /// The press that dragged the toolbar ended: the pointer goes back to being heard where it is.
    fn drag_end(&self) {
        self.grab.set(None);
        self.handle.release_pointer();
    }

    /// A key went down in the toolbar: whether the tool took it.
    pub fn key(self: &Rc<Self>, key: &str, modifiers: &Modifiers, repeat: bool) -> bool {
        if modifiers.ctrl || modifiers.alt || modifiers.logo {
            return false;
        }
        let step = if modifiers.shift { 10.0 } else { 1.0 };
        match key {
            "Escape" => {
                if !repeat {
                    let what = self.tool.borrow_mut().escape();
                    match what {
                        Escape::BackToToolbar => {
                            self.aim();
                            self.publish();
                        }
                        Escape::Close => self.close(),
                    }
                }
                true
            }
            // The QML's shortcut is `enabled: root.opened && overlay.active && !root.optionsOpen && !root.regionDragging`
            // (`CaptureTool.qml:711`): on the settings page Return belongs to the focused button, switch or row.
            "Return" | "KP_Enter" => {
                if !self.tool.borrow().return_takes() {
                    return false;
                }
                if !repeat {
                    self.take();
                }
                true
            }
            "Tab" | "ISO_Left_Tab" => {
                let cycles = self.tool.borrow().tab_cycles_windows();
                if cycles {
                    let back = modifiers.shift || key == "ISO_Left_Tab";
                    self.tool
                        .borrow_mut()
                        .cycle_window(if back { -1 } else { 1 });
                    self.publish();
                    true
                } else {
                    self.tool.borrow_mut().set_button_focus(true);
                    false
                }
            }
            "Left" | "Right" | "Up" | "Down" => {
                let (dx, dy) = match key {
                    "Left" => (-step, 0.0),
                    "Right" => (step, 0.0),
                    "Up" => (0.0, -step),
                    _ => (0.0, step),
                };
                let moved = self.tool.borrow_mut().nudge(dx, dy);
                if moved {
                    self.publish();
                }
                moved
            }
            _ => false,
        }
    }

    /// The status the export answers, as the QML's `capture status` did.
    pub fn status(&self) -> String {
        let card = self.card_rect();
        let tool = self.tool.borrow();
        let region = tool.region();
        let screen = tool.screens().get(tool.active());
        let o = &tool.options;
        serde_json::json!({
            "opened": tool.opened(),
            "state": state_name(tool.state()),
            "optionsOpen": tool.options_open(),
            "ready": tool.capabilities.ready,
            "cleanStop": tool.capabilities.clean_stop,
            "kind": o.get("kind"),
            "target": o.get("target"),
            "screen": screen.map(|s| s.name.clone()),
            "region": region.map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height})),
            "message": tool.message(),
            "advanced": tool.advanced(),
            "dragging": tool.dragging(),
            "dimmed": self.dimmed.get(),
            "window": tool.selected_window().map(|w| w.id),
            "windowApp": tool.selected_window().map(|w| w.app_id.clone()),
            "toolbar": card.map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height})),
            "activations": self.activations.get(),
            "countdown": self.progress.borrow().countdown,
            "started": self.progress.borrow().started,
            "recording": self.progress.borrow().target,
            "recordingRegion": self.progress.borrow().region.map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height})),
            "saved": self.progress.borrow().saved,
            "result": self.progress.borrow().message,
            "picture": !self.frozen.borrow().token.is_empty(),
        })
        .to_string()
    }

    /// The preferences as the status of `options` answers them.
    pub fn options_json(&self) -> String {
        let tool = self.tool.borrow();
        let map: serde_json::Map<String, serde_json::Value> = Options::KEYS
            .iter()
            .filter_map(|key| {
                tool.options
                    .get(key)
                    .map(|value| ((*key).to_owned(), value.into()))
            })
            .collect();
        serde_json::Value::Object(map).to_string()
    }

    /// Whether a countdown, a start, a recording or its writing out is under way (`busy`).
    fn under_way(&self) -> bool {
        self.tool.borrow().state().busy()
    }

    /// `capture::open`: opens the selector, or says why not.
    ///
    /// # Errors
    ///
    /// A capture is under way.
    pub fn try_open(self: &Rc<Self>) -> Result<(), String> {
        if self.under_way() {
            return Err(BUSY.to_owned());
        }
        self.open();
        Ok(())
    }

    /// `configure`: preferences and a region, all checked before any applies (`CaptureOptions.validate`).
    ///
    /// # Errors
    ///
    /// The text of the first thing wrong, in the QML's words: a capture is under way, a setting or the region is not allowed, or
    /// the window target is asked for where windows cannot be captured.
    pub fn configure(
        self: &Rc<Self>,
        changes: &[(String, String)],
        region: Option<Region>,
    ) -> Result<(), String> {
        if self.under_way() {
            return Err(NO_CHANGE.to_owned());
        }
        let (options, extent) = {
            let tool = self.tool.borrow();
            let extent = tool
                .screens()
                .get(tool.active())
                .map(Screen::extent)
                .unwrap_or(crate::region::Extent {
                    width: 0.0,
                    height: 0.0,
                });
            (tool.options.clone(), extent)
        };
        let pairs: Vec<(&str, &str)> = changes
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let next = crate::options::validate(&options, &pairs, region, extent)
            .map_err(|refused| refused.0)?;
        let window_asked = changes
            .iter()
            .any(|(key, value)| key == "target" && value == "window");
        if window_asked && self.window_unavailable() {
            return Err(NO_WINDOW.to_owned());
        }
        {
            let mut tool = self.tool.borrow_mut();
            tool.options = next;
            if let Some(region) = region {
                tool.set_region(region);
            }
        }
        self.save();
        self.aim();
        self.publish();
        Ok(())
    }

    /// Whether the recorder is up and cannot capture windows (`ready && !capabilities.window`).
    fn window_unavailable(&self) -> bool {
        let tool = self.tool.borrow();
        tool.capabilities.ready && !tool.capabilities.window
    }

    /// `capture::show`: chooses the mode and the target, leaving out what is empty, and opens the selector (`IpcHandler.show`).
    ///
    /// # Errors
    ///
    /// The mode or the target is not one of the choices, a capture is under way, or the window target is asked for where windows
    /// cannot be captured.
    pub fn show(self: &Rc<Self>, kind: &str, target: &str) -> Result<(), String> {
        if !kind.is_empty() && Kind::parse(kind).is_none() {
            return Err("Unknown capture mode".to_owned());
        }
        if !target.is_empty() && Target::parse(target).is_none() {
            return Err("Unknown capture target".to_owned());
        }
        if self.under_way() {
            return Err(BUSY.to_owned());
        }
        if target == "window" && self.window_unavailable() {
            return Err(NO_WINDOW.to_owned());
        }
        {
            let mut tool = self.tool.borrow_mut();
            for (key, value) in [("kind", kind), ("target", target)] {
                if !value.is_empty() {
                    // Checked above.
                    let _ = tool.options.set(key, value);
                }
            }
        }
        self.save();
        self.aim();
        self.publish();
        self.open();
        Ok(())
    }

    /// `open` with the settings page up (`openOptions`).
    ///
    /// # Errors
    ///
    /// A capture is under way: the QML's `openOptions` went through `configureOptions`, which refused then.
    pub fn open_options(self: &Rc<Self>) -> Result<(), String> {
        if self.under_way() {
            return Err(NO_CHANGE.to_owned());
        }
        self.open();
        self.set_settings(true);
        Ok(())
    }

    /// Asks the shell for a turn when a face changed outside a pointer or a key.
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.borrow_mut() = Some(waker);
    }
}

/// Removes the files of frozen pictures.
fn remove(frozen: &Frozen) {
    for file in frozen.files() {
        let _ = std::fs::remove_file(file);
    }
}

fn state_name(state: State) -> &'static str {
    match state {
        State::Idle => "idle",
        State::Preparing => "preparing",
        State::Selecting => "selecting",
        State::Countdown => "countdown",
        State::Starting => "starting",
        State::Recording => "recording",
        State::Finalizing => "finalizing",
        State::Saved => "saved",
        State::Error => "error",
    }
}

/// Which card a tooltip's anchor is in.
#[derive(Clone, Copy)]
enum TipFrom {
    Toolbar,
    Close,
}

/// The close button's card: 32 px, centred on the toolbar's top right corner, in global pixels.
fn close_rect(output: &OutputInfo, card: &Card) -> Rect {
    Rect::new(
        output.x + card.x + card.width - CLOSE / 2.0,
        output.y + card.y - CLOSE / 2.0,
        CLOSE,
        CLOSE,
    )
}

/// The selector card's content: the root, and the pointer read by the tool before the tree could.
struct OverlayContent {
    inner: EmbedContent,
    core: Rc<Core>,
    screen: usize,
    /// The set of cards it is of.
    set: u64,
    /// Whether it still has to tell the tool its picture has landed.
    waiting: bool,
    /// Where the pointer last was on the card, for the cursor.
    at: Option<(f64, f64)>,
}

impl OverlayContent {
    fn pointer(&mut self, x: f64, y: f64) {
        self.at = Some((x, y));
        self.core.tool.borrow_mut().moved(self.screen, x, y);
        self.core.publish();
    }
}

impl Content for OverlayContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        // A toolbar that is being dragged has the pointer given to the selector under it (`Core::drag`): what the selector hears is
        // a place on the output, which a card that moves under the pointer cannot give.
        if self.core.grab.get().is_some() {
            match input {
                Input::PointerMove { x, y } | Input::PointerEnter { x, y } => {
                    self.core.drag_to(self.screen, *x, *y);
                }
                Input::PointerButton {
                    x,
                    y,
                    button: Button::Left,
                    pressed: false,
                } => {
                    self.core.drag_to(self.screen, *x, *y);
                    self.core.drag_end();
                }
                _ => {}
            }
            return;
        }
        match input {
            Input::PointerMove { x, y } | Input::PointerEnter { x, y } => self.pointer(*x, *y),
            Input::PointerLeave => {
                self.at = None;
                self.core.tool.borrow_mut().left();
                self.core.publish();
            }
            Input::PointerButton {
                x,
                y,
                button: Button::Left,
                pressed,
            } => {
                self.at = Some((*x, *y));
                if *pressed {
                    self.core.tool.borrow_mut().press(self.screen, *x, *y);
                    self.core.publish();
                } else {
                    self.core.tool.borrow_mut().release();
                    self.core.click(self.screen, *x, *y);
                }
            }
            Input::Touch { phase, x, y, .. } => {
                match phase {
                    TouchPhase::Down => self.core.tool.borrow_mut().press(self.screen, *x, *y),
                    TouchPhase::Move => self.core.tool.borrow_mut().moved(self.screen, *x, *y),
                    TouchPhase::Up => {
                        self.core.tool.borrow_mut().release();
                        self.core.click(self.screen, *x, *y);
                        return;
                    }
                    TouchPhase::Cancel => self.core.tool.borrow_mut().release(),
                }
                self.core.publish();
            }
            _ => {}
        }
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
        if self.waiting {
            let whole = self.inner.root_mut().is_whole();
            self.waiting = !whole;
            self.core.card_tick(self.set, self.screen, whole, now);
        }
        self.core.veil_check(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        // Ticked again when the veil would give up on the pictures, whatever else is due.
        [self.inner.next_frame_due(), self.core.veil_deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        let Some((x, y)) = self.at else {
            return Cursor::Default;
        };
        match self.core.tool.borrow().pointer(self.screen, x, y) {
            Pointer::Arrow => Cursor::Default,
            Pointer::Crosshair => Cursor::Other("crosshair"),
            Pointer::Grab => Cursor::Grab,
            Pointer::Grabbing => Cursor::Grabbing,
            Pointer::Resize(index) => {
                let handle = RegionHandle::ALL[index];
                if handle.horizontal_edge() {
                    Cursor::NsResize
                } else if handle.vertical_edge() {
                    Cursor::EwResize
                } else if handle.x == handle.y {
                    Cursor::Other("nwse-resize")
                } else {
                    Cursor::Other("nesw-resize")
                }
            }
        }
    }

    fn label(&self) -> String {
        "Capture selector".to_owned()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.core.set_waker(waker.clone());
        self.inner.set_waker(waker);
    }
}

/// The toolbar card's content: the root, with the keys the tool takes read first and the pages stepped each frame.
struct BarContent {
    inner: EmbedContent,
    core: Rc<Core>,
}

impl BarContent {
    /// Tab past the toolbar's last button, or Shift+Tab past its first, reaches the close card: in the QML the close button is
    /// one more Tab stop of the toolbar's window. The turn that moved the focus notes the wrap, and it may draw nothing.
    fn hand_over(&mut self) {
        if self.inner.take_focus_left().is_some() {
            self.core.focus_close();
        }
    }
}

impl Content for BarContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        match input {
            Input::Key {
                key,
                pressed: true,
                modifiers,
                repeat,
                ..
            } => {
                if self.core.key(key, modifiers, *repeat) {
                    return;
                }
            }
            Input::PointerButton { pressed: true, .. } => {
                self.core.tool.borrow_mut().set_button_focus(true);
            }
            _ => {}
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.core.frame.set(now);
        if self.core.needs_step(now) {
            self.core.step(now);
        }
        self.core.pump_tip(now);
        self.inner.tick(now);
        self.hand_over();
        self.core.veil_check(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let now = self.core.clock();
        if self.core.needs_step(now) {
            return Some(now);
        }
        [
            self.core.tip.borrow().next_due(),
            self.inner.next_frame_due(),
            self.core.veil_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let damage = self.inner.render(frame);
        self.hand_over();
        damage
    }

    fn cursor(&self) -> Cursor {
        if self.core.grab.get().is_some() {
            Cursor::Grabbing
        } else {
            self.inner.cursor()
        }
    }

    fn label(&self) -> String {
        "Capture toolbar".to_owned()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.core.set_waker(waker.clone());
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        true
    }
}

/// A card whose content is just a root.
struct PlainContent {
    inner: EmbedContent,
    /// What the close card does with Tab and Escape, which its tree cannot: it is the toolbar's last stop.
    keys: Option<CloseKeys>,
}

/// The close card's keys: the tool's own (Escape, Return, the arrows) are the toolbar's, and Tab or Shift+Tab, which wrap round its
/// one button, give the keyboard back to the toolbar.
struct CloseKeys {
    core: std::rc::Weak<Core>,
}

impl PlainContent {
    /// Tab or Shift+Tab wrapped round the card's one button: the keyboard goes back to the toolbar. The turn
    /// that wraps the focus notes it and draws nothing (the focus stays on the one button), so it is read in the tick as well.
    fn hand_back(&mut self) {
        if self.keys.is_some()
            && self.inner.take_focus_left().is_some()
            && let Some(core) = self.keys.as_ref().and_then(|keys| keys.core.upgrade())
        {
            core.focus_toolbar();
        }
    }
}

impl Content for PlainContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        // The tool's own keys (`CaptureTool.qml:705-725` are application shortcuts, so they act whichever button has the focus):
        // the card hands them to the toolbar's handler, so Escape goes back from the settings page before it closes, Return takes
        // the capture and the arrows nudge the region.
        if let (
            Some(keys),
            Input::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            },
        ) = (&self.keys, input)
            && matches!(
                key.as_str(),
                "Escape" | "Return" | "KP_Enter" | "Left" | "Right" | "Up" | "Down"
            )
            && let Some(core) = keys.core.upgrade()
            && core.key(key, modifiers, *repeat)
        {
            return;
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
        self.hand_back();
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let damage = self.inner.render(frame);
        self.hand_back();
        damage
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        "Close capture".to_owned()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }
}
