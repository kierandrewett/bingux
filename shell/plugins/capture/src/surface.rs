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
    Attach, Button, Caps, Content, Cursor, Damage, Frame, Handle, Input, Modifiers, Motion,
    OutputInfo, PopupId, PopupSpec, Rect, TouchPhase, Waker,
};
use bingux_ui::desktop::{
    AnchorRect, CaptureDrag, CaptureKind, CaptureOptionsView, CaptureOverlayView, CapturePages,
    CaptureRect, CaptureTarget, CaptureToolbarActions, CaptureToolbarView, CaptureWindowView,
    capture_close_button, capture_overlay, capture_settings_height, capture_toolbar, desktop_scope,
    flat_desktop_scope,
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
use crate::tool::{Pointer, Screen, TakeRequest, Tool, Window};

/// What the selector says at its top while the tool cannot read the screen: the QML's line when the picture could not be frozen
/// (`CaptureTool.qml:454-455`, "Live preview" and the reason).
pub const NO_PREVIEW: &str = "Live preview · Gnoblin cannot capture the screen yet";
/// What the Save to row says while a plugin has no file chooser.
pub const NO_CHOOSER: &str =
    "Choosing a folder needs a file chooser that Gnoblin does not give a plugin yet";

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
    /// A problem worth a log line.
    fn warn(&self, text: &str);
}

/// The settings page the pages are cut for, as `Options` states them.
fn options_view(tool: &Tool) -> CaptureOptionsView {
    let o = &tool.options;
    let text = |key: &str| o.get(key).unwrap_or_default();
    CaptureOptionsView {
        video: o.kind == Kind::Recording,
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
        backend: text("backend"),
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

/// The tool: model, cards and files.
pub struct Core {
    handle: Handle,
    tool: RefCell<Tool>,
    outputs: Rc<RefCell<Vec<OutputInfo>>>,
    caps: Box<dyn Fn() -> Caps>,
    windows: Box<dyn Fn() -> Vec<Window>>,
    outside: Box<dyn Outside>,
    store: Option<Store>,
    overlays: RefCell<Vec<Overlay>>,
    bar: RefCell<Option<Bar>>,
    pages: RefCell<Pages>,
    /// Where a drag left the toolbar (`movedX`, `movedY`), kept while the plugin runs.
    moved: Cell<Option<(f64, f64)>>,
    /// The toolbar's top left and the press that grabbed it, while it is dragged.
    grab: Cell<Option<((f64, f64), (f64, f64))>>,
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
}

impl Core {
    /// A tool over `tool`, drawn on cards of `handle`'s shell.
    pub fn new(
        handle: Handle,
        tool: Tool,
        store: Option<Store>,
        outputs: Rc<RefCell<Vec<OutputInfo>>>,
        caps: Box<dyn Fn() -> Caps>,
        windows: Box<dyn Fn() -> Vec<Window>>,
        outside: Box<dyn Outside>,
    ) -> Rc<Self> {
        let now = Instant::now();
        let height = f64::from(capture_settings_height(&options_view(&tool)));
        Rc::new(Self {
            handle,
            tool: RefCell::new(tool),
            outputs,
            caps,
            windows,
            outside,
            store,
            overlays: RefCell::new(Vec::new()),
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
            .borrow()
            .iter()
            .map(|known| {
                self.handle
                    .output(&known.connector)
                    .unwrap_or_else(|| known.clone())
            })
            .filter(|output| output.enabled)
            .collect();
        outputs.sort_by_key(|output| !output.primary);
        outputs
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
            // There is no recording or countdown without a way to capture, so these are the tool's own phases and not reachable;
            // the model still answers them as the QML does.
            Press::Stop | Press::Cancel => self.tool.borrow_mut().close(),
        }
    }

    /// Opens the selector over every output with the toolbar on the first. Nothing happens when it is up.
    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        let outputs = self.outputs_in_order();
        if outputs.is_empty() {
            self.outside
                .warn("capture: there is no output to open the selector on");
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
            tool.capabilities.window_picker = true;
            tool.open();
            tool.set_windows((self.windows)());
            tool.set_message(NO_PREVIEW);
        }
        let now = self.clock();
        {
            let mut pages = self.pages.borrow_mut();
            pages.settings = Tween::at(0.0, now);
            pages.resize = Tween::at(0.0, now);
        }
        let mut overlays = Vec::new();
        for (index, output) in outputs.iter().enumerate() {
            overlays.push(self.open_overlay(index, output));
        }
        *self.overlays.borrow_mut() = overlays;
        self.open_bar(&outputs);
        self.outside.panel(true);
        self.publish();
    }

    /// Closes the selector and the toolbar.
    pub fn close(&self) {
        let was_open = self.tool.borrow().opened();
        self.tool.borrow_mut().close();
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
        if was_open {
            self.outside.panel(false);
        }
    }

    fn appearance(&self) -> Appearance {
        let caps = (self.caps)();
        let mut appearance = Appearance::default();
        appearance.reduced_motion |= caps.reduced_motion || !caps.program;
        appearance
    }

    /// The selector card over `output`.
    fn open_overlay(self: &Rc<Self>, index: usize, output: &OutputInfo) -> Overlay {
        let rect = Rect::new(output.x, output.y, output.width, output.height);
        let mut spec = PopupSpec::new("bingux-capture", rect, (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.free = true;
        spec.keyboard = false;
        spec.grab = false;
        spec.close_on_escape = false;
        let face = Shared::new(self.overlay_view(index));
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
        };
        let card = self.handle.open_popup(spec, Box::new(content));
        Overlay { card, face }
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
        let close_id = self
            .handle
            .open_popup(close_spec, Box::new(PlainContent { inner: button }));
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
            target: ui_target(tool.options.target),
            kind: match tool.options.kind {
                Kind::Screenshot => CaptureKind::Screenshot,
                Kind::Recording => CaptureKind::Recording,
            },
            window_enabled: tool.window_enabled(),
            kind_enabled: true,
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
                target: ui_target(tool.options.target),
                region: CaptureRect::default(),
                window: None,
                top: 0.0,
                message: String::new(),
                handle: None,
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
        let window = (tool.options.target == Target::Window && tool.direct_window_picker())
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
            target: ui_target(tool.options.target),
            region,
            window,
            top: self.bar_room(index),
            message: tool.message().to_owned(),
            handle: active.then(|| tool.hover_handle()).flatten(),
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
    fn aim(&self, now: Instant) {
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
        let _ = now;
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
                advanced.aim(advanced.clock());
                advanced.publish();
            }),
            on_folder: EventHandler::new(move |()| {
                folder.tool.borrow_mut().set_message(NO_CHOOSER);
                folder.publish();
            }),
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
        self.aim(self.clock());
        self.publish();
    }

    fn save(&self) {
        let Some(store) = &self.store else {
            return;
        };
        if let Err(error) = store.save(&self.tool.borrow().options) {
            self.outside.warn(&format!(
                "capture: the preferences could not be saved in {}: {error}",
                store.path().display()
            ));
        }
    }

    /// The settings toggle, and Escape from the page.
    pub fn set_settings(self: &Rc<Self>, open: bool) {
        // The button under the pointer goes with its page, and takes its tooltip.
        self.tip.borrow_mut().hovered(None, self.clock());
        self.tool.borrow_mut().set_options_open(open);
        self.aim(self.clock());
        self.publish();
        self.wake();
    }

    /// The shutter, or Return.
    pub fn take(self: &Rc<Self>) {
        let request = self.tool.borrow_mut().take();
        match request {
            Some(request) => {
                self.outside.take(&request);
                self.close();
            }
            None => self.publish(),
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
            }
            CaptureDrag::Move(x, y) => {
                let Some((start, origin)) = self.grab.get() else {
                    return;
                };
                let now = self.clock();
                let current = self.bar.borrow().as_ref().map(|b| b.at.get()).unwrap_or(at);
                let point = (current.x + f64::from(x), current.y + f64::from(y));
                self.moved.set(Some((
                    start.0 + point.0 - origin.0,
                    start.1 + point.1 - origin.1,
                )));
                self.step(now);
            }
            CaptureDrag::End => self.grab.set(None),
        }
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
                            self.aim(self.clock());
                            self.publish();
                        }
                        Escape::Close => self.close(),
                    }
                }
                true
            }
            "Return" | "KP_Enter" => {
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
            "kind": o.get("kind"),
            "target": o.get("target"),
            "screen": screen.map(|s| s.name.clone()),
            "region": region.map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height})),
            "message": tool.message(),
            "advanced": tool.advanced(),
            "dragging": tool.dragging(),
            "dimmed": self.dimmed.get(),
            "window": tool.selected_window().map(|w| w.id),
            "toolbar": card.map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height})),
            "activations": self.activations.get(),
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

    /// `configure`: preferences and a region, all checked before any applies (`CaptureOptions.validate`). Returns the error text
    /// of the first thing wrong.
    pub fn configure(
        self: &Rc<Self>,
        changes: &[(String, String)],
        region: Option<Region>,
    ) -> Result<(), String> {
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
        {
            let mut tool = self.tool.borrow_mut();
            tool.options = next;
            if let Some(region) = region {
                tool.set_region(region);
            }
        }
        self.save();
        self.aim(self.clock());
        self.publish();
        Ok(())
    }

    /// `open` with the settings page up (`openOptions`).
    pub fn open_options(self: &Rc<Self>) {
        self.open();
        self.set_settings(true);
    }

    /// Asks the shell for a turn when a face changed outside a pointer or a key.
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.borrow_mut() = Some(waker);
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
                } else {
                    self.core.tool.borrow_mut().release();
                }
                self.core.publish();
            }
            Input::Touch { phase, x, y, .. } => {
                match phase {
                    TouchPhase::Down => self.core.tool.borrow_mut().press(self.screen, *x, *y),
                    TouchPhase::Move => self.core.tool.borrow_mut().moved(self.screen, *x, *y),
                    TouchPhase::Up | TouchPhase::Cancel => self.core.tool.borrow_mut().release(),
                }
                self.core.publish();
            }
            _ => {}
        }
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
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
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let now = self.core.clock();
        if self.core.needs_step(now) {
            return Some(now);
        }
        [
            self.core.tip.borrow().next_due(),
            self.inner.next_frame_due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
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
}

impl Content for PlainContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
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

/// The outputs, as the carrier surface learns them: a surface on every output that draws nothing and takes no input, so that the
/// plugin knows the outputs.
pub struct Carrier {
    outputs: Rc<RefCell<Vec<OutputInfo>>>,
    output: OutputInfo,
}

impl Carrier {
    /// The carrier of the output `attach` describes.
    pub fn new(outputs: &Rc<RefCell<Vec<OutputInfo>>>, attach: &Attach) -> Self {
        let mut list = outputs.borrow_mut();
        list.retain(|known| known.id != attach.output.id);
        list.push(attach.output.clone());
        Self {
            outputs: Rc::clone(outputs),
            output: attach.output.clone(),
        }
    }
}

impl Drop for Carrier {
    fn drop(&mut self) {
        self.outputs
            .borrow_mut()
            .retain(|known| known.id != self.output.id);
    }
}

impl Content for Carrier {
    fn resize(&mut self, _width: f64, _height: f64, _scale: f64, _caps: &Caps) {}

    fn input(&mut self, _input: &Input) {}

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, _frame: &mut Frame) -> Damage {
        Damage::none()
    }
}
