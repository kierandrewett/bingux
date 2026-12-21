//! The notifications hub: the model, the toasts that show it and the history centre, on the host.
//!
//! A toast is a free card of the host ([`PopupSpec::free`]): its own node, tight to the card, over the desktop with
//! nothing round it, so a click beside it reaches the window beneath. Sliding in and out and re-flowing are the
//! compositor's timed writes on the node; the expiry ring, hover and swipe are the card's own. The history centre is one
//! modal popup with the list in it.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Border, Caps, Content, Curve, Handle, Hooks, Look, Motion, PopupId, PopupSpec, Rect, Rgba,
    Shadow,
};
use bingux_ui::desktop::{CardFill, HistoryGroup, PopupChrome, Swipe};
use bingux_ui::embed::{Appearance, Shared};
use bingux_ui::style::Desk;
use bingux_ui::theme::Tokens;

use crate::model::{Change, Entry, Incoming, Model};
use crate::view::{
    Cmd, HistoryView, Measured, Sink, ToastView, card_data, history_root, toast_root,
};

/// The card's width and the gap to the screen edge, `Theme.notificationWidth` and `Theme.padding`.
pub const CARD: f64 = 384.0;
pub const EDGE_GAP: f64 = 12.0;
/// The top of the first toast: `Theme.barHeight + Theme.gap`.
pub const TOP: f64 = 40.0;
/// The gap between toasts.
pub const GAP: f64 = 8.0;
/// How far a card slides: `Theme.notificationWidth + Theme.padding`.
pub const SLIDE: f64 = 396.0;
/// A toast's slide, a card's dismissal and the history's slide (`Theme.notificationMotion`, 300 ms for history).
pub const TOAST_MOTION: Duration = Duration::from_millis(420);
pub const REFLOW_MOTION: Duration = Duration::from_millis(260);
pub const HISTORY_SLIDE: Duration = Duration::from_millis(300);
pub const HISTORY_FADE_IN: Duration = Duration::from_millis(160);
/// The ring repaints this often (`NotificationStack.qml`'s 40 ms timer).
pub const RING_TICK: Duration = Duration::from_millis(40);
/// The history card's gutter and its width: the column plus the gutters the shadows reach into.
pub const HISTORY_GUTTER: f64 = 12.0;
pub const HISTORY_WIDTH: f64 = CARD + 2.0 * HISTORY_GUTTER;
const GUESS: f64 = 115.0;

/// What the hub tells the rest of the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// The history's size: the bell's badge.
    Count(usize),
    /// A toast went to the history: the badge's echo.
    Archived,
    /// The history centre opened or closed.
    History(bool),
    /// Do Not Disturb changed.
    DoNotDisturb(bool),
}

/// What the hub asks of the world.
pub trait Backend {
    fn invoke(&self, id: u32, action: &str);
    fn dismiss(&self, id: u32);
    fn persist(&self, text: String);
    fn out(&self, out: Out);
    /// The primary output's rectangle in global logical pixels.
    fn output(&self) -> Option<Rect>;
    /// Wants `hub.advance` called at `at` (replaces the last wish); `None` when nothing is due.
    fn wake_at(&self, at: Option<Instant>);
}

/// How the shell's motion is: the compositor's reduced-motion setting and the renderer's palette are known when the first
/// card is made.
#[derive(Clone, Copy, Debug, Default)]
pub struct Motion_ {
    pub reduced: bool,
    pub flat: bool,
}

struct Toast {
    key: String,
    popup: PopupId,
    view: Shared<ToastView>,
    height: f64,
    /// Where its top is, once placed.
    y: Option<f64>,
    leaving: bool,
    offset: f32,
}

struct History {
    popup: PopupId,
    view: Shared<HistoryView>,
    height: f64,
    closing: bool,
}

struct Core {
    model: Model,
    handle: Option<Handle>,
    backend: Rc<dyn Backend>,
    toasts: Vec<Toast>,
    history: Option<History>,
    expanded: HashSet<String>,
    closes: Vec<(Instant, PopupId, bool)>,
    next_ring: Option<Instant>,
    look: Motion_,
    appearance: Appearance,
    me: std::rc::Weak<Hub>,
}

/// The hub. Clone the `Rc`.
pub struct Hub {
    core: RefCell<Core>,
}

fn colour(bytes: [u8; 4]) -> Rgba {
    Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3])
}

/// A toast's node effects: the 16 px corner, the two outlines and the soft shadow under it.
pub fn toast_look(appearance: &Appearance, flat: bool) -> Look {
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    let tokens = if flat { tokens.flat_desktop() } else { tokens };
    let chrome = PopupChrome::of(&tokens);
    Look {
        radius: f64::from(Desk::NOTIFICATION_RADIUS),
        background: None,
        shadows: if flat {
            Vec::new()
        } else {
            vec![Shadow {
                offset_x: 0.0,
                offset_y: 3.0,
                blur: 6.0,
                spread: 0.0,
                colour: Rgba::new(0, 0, 0, 56),
                inset: false,
            }]
        },
        borders: vec![
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outline),
                inset: true,
            },
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outer_outline),
                inset: false,
            },
        ],
        blur: None,
    }
}

impl Hub {
    pub fn new(session: &str, backend: Rc<dyn Backend>, appearance: Appearance) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            core: RefCell::new(Core {
                model: Model::new(session),
                handle: None,
                backend,
                toasts: Vec::new(),
                history: None,
                expanded: HashSet::new(),
                closes: Vec::new(),
                next_ring: None,
                look: Motion_ {
                    reduced: appearance.reduced_motion,
                    flat: false,
                },
                appearance,
                me: me.clone(),
            }),
        })
    }

    /// The host is up: cards can be opened.
    pub fn install(&self, handle: Handle, caps: &Caps) {
        let mut core = self.core.borrow_mut();
        core.handle = Some(handle);
        core.look.flat = !caps.program;
        core.look.reduced |= caps.reduced_motion || !caps.program;
    }

    pub fn restore(&self, text: &str) {
        let mut core = self.core.borrow_mut();
        core.model.restore(crate::model::decode(text));
        let count = core.model.entries.len();
        core.backend.out(Out::Count(count));
    }

    pub fn count(&self) -> usize {
        self.core.borrow().model.entries.len()
    }

    pub fn history_open(&self) -> bool {
        self.core
            .borrow()
            .history
            .as_ref()
            .is_some_and(|h| !h.closing)
    }

    pub fn do_not_disturb(&self) -> bool {
        self.core.borrow().model.do_not_disturb
    }

    /// The keys of the toasts on screen, newest first.
    pub fn toast_keys(&self) -> Vec<String> {
        self.core
            .borrow()
            .model
            .toasts()
            .iter()
            .map(|e| e.key.clone())
            .collect()
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.core.borrow().model.entries.clone()
    }

    // ---- what comes in ----------------------------------------------------------------------------------------------

    pub fn received(&self, incoming: Incoming, received_ms: i64, now: Instant) {
        let changes = self
            .core
            .borrow_mut()
            .model
            .received(incoming, received_ms, now);
        self.apply(changes, now);
    }

    pub fn closed(&self, id: u32, by_sender: bool, now: Instant) {
        let changes = self.core.borrow_mut().model.closed(id, by_sender);
        self.apply(changes, now);
    }

    pub fn set_do_not_disturb(&self, on: bool, now: Instant) {
        let changes = self.core.borrow_mut().model.set_do_not_disturb(on);
        self.core.borrow().backend.out(Out::DoNotDisturb(on));
        self.apply(changes, now);
    }

    pub fn dismiss_all(&self, now: Instant) {
        let (ids, changes) = {
            let mut core = self.core.borrow_mut();
            let keys: Vec<String> = core.model.entries.iter().map(|e| e.key.clone()).collect();
            let mut ids = Vec::new();
            let mut changes = Vec::new();
            for key in keys {
                if let Some((c, id)) = core.model.remove(&key) {
                    changes.extend(c);
                    ids.extend(id);
                }
            }
            (ids, changes)
        };
        let backend = self.core.borrow().backend.clone();
        for id in ids {
            backend.dismiss(id);
        }
        self.apply(changes, now);
        let empty = self.core.borrow().model.entries.is_empty();
        if empty {
            self.close_history(now);
        }
    }

    // ---- toasts -----------------------------------------------------------------------------------------------------

    fn apply(&self, changes: Vec<Change>, now: Instant) {
        for change in changes {
            match change {
                Change::Toast(key) => self.show_toast(&key, now),
                Change::Archived(key) => {
                    self.leave(&key, now);
                    self.core.borrow().backend.out(Out::Archived);
                }
                Change::Removed(key) => self.leave(&key, now),
                Change::Updated(key) => self.refresh_toast(&key, now),
            }
        }
        self.relayout(now);
        self.refresh_history();
        let (count, text) = {
            let core = self.core.borrow();
            (
                core.model.entries.len(),
                crate::model::encode(&core.model.saved()),
            )
        };
        let backend = self.core.borrow().backend.clone();
        backend.out(Out::Count(count));
        backend.persist(text);
        self.schedule(now);
    }

    fn toast_view(core: &Core, entry: &Entry, offset: f32, now: Instant) -> ToastView {
        ToastView {
            key: entry.key.clone(),
            data: card_data(entry),
            elapsed: entry.elapsed(now),
            offset,
            flat: core.look.flat,
        }
    }

    fn show_toast(&self, key: &str, now: Instant) {
        let mut core = self.core.borrow_mut();
        let Some(entry) = core.model.get(key).cloned() else {
            return;
        };
        if let Some(at) = core.toasts.iter().position(|t| t.key == key) {
            // Sent again: the same card, new text, and its time starts over.
            let offset = core.toasts[at].offset;
            if let Some(view) = Self::toast_view_of(&core.model, key, offset, core.look.flat, now) {
                core.toasts[at].view.set(view);
            }
            return;
        }
        let Some(handle) = core.handle.clone() else {
            return;
        };
        let view = Shared::new(Self::toast_view(&core, &entry, 0.0, now));
        let height = Rc::new(Cell::new(0.0_f32));
        let sink = Self::sink_of(core.me.clone(), true);
        let appearance = core.appearance.clone();
        let look = toast_look(&appearance, core.look.flat);
        let me = core.me.clone();
        let key_owned = key.to_owned();
        let build_view = view.clone();
        let popup = {
            let build_key = key_owned.clone();
            let cell = height.clone();
            handle.open_popup_with({
                let handle = handle.clone();
                let me = me.clone();
                move || {
                    let hub = me.upgrade()?;
                    let rect = hub.toast_rect(&build_key)?;
                    let mut spec = PopupSpec::new("bingux-toast", rect, (rect.width, rect.height));
                    spec.rect = Some(rect);
                    spec.free = true;
                    spec.keyboard = false;
                    spec.close_on_escape = false;
                    spec.look = look;
                    let inner = EmbedContent::new(
                        toast_root(build_view, sink, cell.clone()),
                        (rect.width as f32, rect.height as f32),
                        1.0,
                        appearance,
                    );
                    let report_me = me.clone();
                    let report_key = build_key.clone();
                    let _ = handle;
                    Some((
                        spec,
                        Box::new(Measured {
                            inner,
                            height: cell,
                            reported: 0.0,
                            on_height: Box::new(move |h| {
                                if let Some(hub) = report_me.upgrade() {
                                    hub.measured(&report_key, f64::from(h));
                                }
                            }),
                            on_key: None,
                        }) as Box<dyn Content>,
                    ))
                }
            })
        };
        core.toasts.insert(
            0,
            Toast {
                key: key_owned,
                popup,
                view,
                height: GUESS,
                y: None,
                leaving: false,
                offset: 0.0,
            },
        );
    }

    fn toast_view_of(
        model: &Model,
        key: &str,
        offset: f32,
        flat: bool,
        now: Instant,
    ) -> Option<ToastView> {
        let entry = model.get(key)?;
        Some(ToastView {
            key: key.to_owned(),
            data: card_data(entry),
            elapsed: entry.elapsed(now),
            offset,
            flat,
        })
    }

    fn refresh_toast(&self, key: &str, now: Instant) {
        let core = self.core.borrow();
        if let Some(toast) = core.toasts.iter().find(|t| t.key == key)
            && let Some(view) =
                Self::toast_view_of(&core.model, key, toast.offset, core.look.flat, now)
        {
            toast.view.set(view);
        }
    }

    /// Where the toast `key` goes now, for the popup that is being made.
    fn toast_rect(&self, key: &str) -> Option<Rect> {
        let core = self.core.borrow();
        let out = core.backend.output()?;
        let toast = core.toasts.iter().find(|t| t.key == key)?;
        let y = toast.y.unwrap_or_else(|| Self::stack_y(&core, key));
        Some(Rect::new(
            out.x + out.width - CARD - EDGE_GAP,
            out.y + y,
            CARD,
            toast.height,
        ))
    }

    /// Where a toast's top is in a stack of the toasts that are not leaving.
    fn stack_y(core: &Core, key: &str) -> f64 {
        let mut y = TOP;
        for toast in core.toasts.iter().filter(|t| !t.leaving) {
            if toast.key == key {
                return y;
            }
            y += toast.height + GAP;
        }
        y
    }

    /// The toast's card turned out `height` tall.
    fn measured(&self, key: &str, height: f64) {
        let now = Instant::now();
        {
            let mut core = self.core.borrow_mut();
            let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key) else {
                return;
            };
            toast.height = height;
            let (popup, handle) = (toast.popup, core.handle.clone());
            if let (Some(handle), Some(out)) = (handle, core.backend.output()) {
                handle.resize_popup(popup, (CARD, height));
                let _ = out;
            }
        }
        self.relayout(now);
    }

    /// Slides a toast out and closes it when it is gone.
    fn leave(&self, key: &str, now: Instant) {
        let mut core = self.core.borrow_mut();
        let reduced = core.look.reduced;
        let Some(out) = core.backend.output() else {
            return;
        };
        let Some(handle) = core.handle.clone() else {
            return;
        };
        let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key && !t.leaving) else {
            return;
        };
        toast.leaving = true;
        let (popup, from) = (toast.popup, f64::from(toast.offset));
        let x = out.x + out.width - CARD - EDGE_GAP;
        if reduced {
            handle.close_popup(popup);
            core.closes.push((now, popup, false));
        } else {
            let _ = from;
            handle.animate_popup(
                popup,
                Motion {
                    property: "x",
                    to: x + SLIDE,
                    seconds: TOAST_MOTION.as_secs_f64(),
                    delay: 0.0,
                    curve: Curve::OutCubic,
                },
            );
            core.closes.push((now + TOAST_MOTION, popup, true));
        }
    }

    /// Moves the toasts that stay to where the stack puts them.
    fn relayout(&self, _now: Instant) {
        let mut core = self.core.borrow_mut();
        let Some(handle) = core.handle.clone() else {
            return;
        };
        let reduced = core.look.reduced;
        let mut y = TOP;
        let origin = core.backend.output().map_or(0.0, |o| o.y);
        let mut plan = Vec::new();
        for toast in core.toasts.iter().filter(|t| !t.leaving) {
            plan.push((toast.key.clone(), toast.popup, y, toast.y));
            y += toast.height + GAP;
        }
        for (key, popup, to, placed) in plan {
            match placed {
                None => {}
                Some(at) if (at - to).abs() < 0.5 => continue,
                Some(_) if reduced => handle.set_popup_number(popup, "y", origin + to),
                Some(_) => handle.animate_popup(
                    popup,
                    Motion {
                        property: "y",
                        to: origin + to,
                        seconds: REFLOW_MOTION.as_secs_f64(),
                        delay: 0.0,
                        curve: Curve::OutCubic,
                    },
                ),
            }
            let first = placed.is_none();
            if let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key) {
                toast.y = Some(to);
                if first {
                    Self::slide_in(&handle, popup, core.backend.output(), reduced);
                }
            }
        }
    }

    fn slide_in(handle: &Handle, popup: PopupId, out: Option<Rect>, reduced: bool) {
        let Some(out) = out else {
            return;
        };
        if reduced {
            return;
        }
        let x = out.x + out.width - CARD - EDGE_GAP;
        handle.set_popup_number(popup, "x", x + SLIDE);
        handle.set_popup_number(
            popup,
            "opacity",
            f64::from(Desk::NOTIFICATION_ENTRANCE_OPACITY),
        );
        for (property, to) in [("x", x), ("opacity", 1.0)] {
            handle.animate_popup(
                popup,
                Motion {
                    property,
                    to,
                    seconds: TOAST_MOTION.as_secs_f64(),
                    delay: 0.0,
                    curve: Curve::OutCubic,
                },
            );
        }
    }

    // ---- the clock --------------------------------------------------------------------------------------------------

    /// Runs what is due: expiry, closing popups, the ring.
    pub fn advance(&self, now: Instant) {
        let changes = self.core.borrow_mut().model.expire(now);
        let due: Vec<(PopupId, bool)> = {
            let mut core = self.core.borrow_mut();
            let (due, later): (Vec<_>, Vec<_>) =
                core.closes.drain(..).partition(|(at, ..)| *at <= now);
            core.closes = later;
            due.into_iter().map(|(_, popup, _)| (popup, true)).collect()
        };
        {
            let mut core = self.core.borrow_mut();
            if let Some(handle) = core.handle.clone() {
                for (popup, _) in &due {
                    handle.close_popup(*popup);
                }
            }
            let gone: HashSet<PopupId> = due.iter().map(|(p, _)| *p).collect();
            core.toasts.retain(|t| !gone.contains(&t.popup));
            if core
                .history
                .as_ref()
                .is_some_and(|h| gone.contains(&h.popup))
            {
                core.history = None;
            }
        }
        if !changes.is_empty() {
            self.apply(changes, now);
        }
        self.repaint_rings(now);
        self.schedule(now);
    }

    fn repaint_rings(&self, now: Instant) {
        let core = self.core.borrow();
        for toast in core.toasts.iter().filter(|t| !t.leaving) {
            if let Some(view) =
                Self::toast_view_of(&core.model, &toast.key, toast.offset, core.look.flat, now)
            {
                toast.view.set(view);
            }
        }
    }

    fn schedule(&self, now: Instant) {
        let mut core = self.core.borrow_mut();
        let ring = core
            .model
            .toasts()
            .iter()
            .any(|e| e.timeout.is_some() && !e.paused)
            .then(|| now + RING_TICK);
        core.next_ring = ring;
        let due = [
            core.model.next_deadline(),
            core.closes.iter().map(|c| c.0).min(),
            ring,
        ]
        .into_iter()
        .flatten()
        .min();
        core.backend.wake_at(due);
    }

    // ---- what a card says ---------------------------------------------------------------------------------------------

    /// A sink for the cards of the toasts (`toast`) or of the history.
    pub fn sink(&self, toast: bool) -> Sink {
        let me = self.core.borrow().me.clone();
        Self::sink_of(me, toast)
    }

    fn sink_of(me: std::rc::Weak<Hub>, toast: bool) -> Sink {
        Rc::new(move |cmd| {
            if let Some(hub) = me.upgrade() {
                hub.command(cmd, toast, Instant::now());
            }
        })
    }

    pub fn command(&self, cmd: Cmd, toast: bool, now: Instant) {
        match cmd {
            Cmd::Hover(key, inside) => {
                self.core.borrow_mut().model.set_paused(&key, inside, now);
                self.schedule(now);
            }
            Cmd::Activate(key) => {
                let target = self
                    .core
                    .borrow()
                    .model
                    .get(&key)
                    .filter(|e| e.default_action)
                    .and_then(|e| e.id);
                if let Some(id) = target {
                    self.core.borrow().backend.invoke(id, "default");
                    if !toast {
                        self.close_history(now);
                    }
                }
            }
            Cmd::Action(key, action) => {
                let target = self
                    .core
                    .borrow()
                    .model
                    .get(&key)
                    .and_then(|e| e.id.filter(|_| e.open));
                if let Some(id) = target {
                    self.core.borrow().backend.invoke(id, &action);
                }
            }
            Cmd::Dismiss(key) => {
                if toast {
                    let changes = self.core.borrow_mut().model.archive(&key);
                    self.apply(changes, now);
                } else {
                    self.remove(&key, now);
                }
            }
            Cmd::Toggle(group) => {
                {
                    let mut core = self.core.borrow_mut();
                    if !core.expanded.remove(&group) {
                        core.expanded.insert(group);
                    }
                }
                self.refresh_history();
            }
            Cmd::Swipe(key, swipe) => self.swipe(&key, swipe, now),
            Cmd::Clear => self.dismiss_all(now),
        }
    }

    fn remove(&self, key: &str, now: Instant) {
        let removed = self.core.borrow_mut().model.remove(key);
        if let Some((changes, id)) = removed {
            if let Some(id) = id {
                self.core.borrow().backend.dismiss(id);
            }
            self.apply(changes, now);
            if self.core.borrow().model.entries.is_empty() {
                self.close_history(now);
            }
        }
    }

    fn swipe(&self, key: &str, swipe: Swipe, now: Instant) {
        let (popup, handle, out, offset) = {
            let mut core = self.core.borrow_mut();
            let (Some(handle), Some(out)) = (core.handle.clone(), core.backend.output()) else {
                return;
            };
            let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key && !t.leaving) else {
                return;
            };
            if let Swipe::Moved(offset) = swipe {
                toast.offset = offset;
            }
            (toast.popup, handle, out, toast.offset)
        };
        let x = out.x + out.width - CARD - EDGE_GAP;
        match swipe {
            Swipe::Moved(_) => {
                self.core.borrow_mut().model.set_paused(key, true, now);
                handle.set_popup_number(popup, "x", x + f64::from(offset));
                self.refresh_toast(key, now);
            }
            Swipe::Released => {
                self.core.borrow_mut().model.set_paused(key, false, now);
                if offset >= bingux_ui::desktop::DISMISS_DISTANCE {
                    let changes = self.core.borrow_mut().model.archive(key);
                    self.apply(changes, now);
                } else {
                    if let Some(toast) = self
                        .core
                        .borrow_mut()
                        .toasts
                        .iter_mut()
                        .find(|t| t.key == key)
                    {
                        toast.offset = 0.0;
                    }
                    handle.animate_popup(
                        popup,
                        Motion {
                            property: "x",
                            to: x,
                            seconds: TOAST_MOTION.as_secs_f64(),
                            delay: 0.0,
                            curve: Curve::OutCubic,
                        },
                    );
                    self.refresh_toast(key, now);
                }
            }
        }
    }

    // ---- the history centre -----------------------------------------------------------------------------------------

    fn history_view(core: &Core, max_list: f32) -> HistoryView {
        let groups = core
            .model
            .groups()
            .into_iter()
            .map(|(key, cards)| HistoryGroup {
                expanded: core.expanded.contains(&key),
                key,
                cards: cards
                    .iter()
                    .map(|e| (e.key.clone(), card_data(e)))
                    .collect(),
            })
            .collect();
        HistoryView {
            groups,
            max_list,
            flat: core.look.flat,
        }
    }

    fn refresh_history(&self) {
        let core = self.core.borrow();
        if let Some(history) = &core.history {
            history.view.set(Self::history_view(&core, 0.0));
        }
    }

    pub fn toggle_history(&self, now: Instant) {
        if self.history_open() {
            self.close_history(now)
        } else {
            self.open_history(now)
        }
    }

    pub fn open_history(&self, now: Instant) {
        if self.history_open() {
            return;
        }
        let archived = self.core.borrow_mut().model.archive_toasts();
        let mut core = self.core.borrow_mut();
        let (Some(handle), Some(out)) = (core.handle.clone(), core.backend.output()) else {
            return;
        };
        let view = Shared::new(Self::history_view(&core, 0.0));
        let height = Rc::new(Cell::new(0.0_f32));
        let sink = Self::sink_of(core.me.clone(), false);
        let appearance = core.appearance.clone();
        let reduced = core.look.reduced;
        let me = core.me.clone();
        let rect = Rect::new(
            out.x + out.width - HISTORY_WIDTH,
            out.y + TOP - 8.0,
            HISTORY_WIDTH,
            120.0,
        );
        let build_view = view.clone();
        let cell = height.clone();
        let popup = handle.open_popup_with({
            let me = me.clone();
            move || {
                let mut spec = PopupSpec::new(
                    "bingux-notifications-history",
                    rect,
                    (rect.width, rect.height),
                );
                spec.rect = Some(rect);
                spec.look = Look::default();
                let dismiss_me = me.clone();
                spec.hooks = Hooks {
                    on_open: None,
                    on_dismiss: Some(Rc::new(move || {
                        if let Some(hub) = dismiss_me.upgrade() {
                            hub.history_gone(Instant::now());
                        }
                    })),
                };
                let inner = EmbedContent::new(
                    history_root(build_view, sink, cell.clone()),
                    (rect.width as f32, rect.height as f32),
                    1.0,
                    appearance,
                );
                let size_me = me.clone();
                let key_me = me.clone();
                Some((
                    spec,
                    Box::new(Measured {
                        inner,
                        height: cell,
                        reported: 0.0,
                        on_height: Box::new(move |h| {
                            if let Some(hub) = size_me.upgrade() {
                                hub.history_measured(f64::from(h));
                            }
                        }),
                        on_key: Some(Box::new(move |key| {
                            if key == "Escape"
                                && let Some(hub) = key_me.upgrade()
                            {
                                hub.close_history(Instant::now());
                            }
                        })),
                    }) as Box<dyn Content>,
                ))
            }
        });
        if !reduced {
            handle.set_popup_number(popup, "x", rect.x + SLIDE);
            handle.set_popup_number(popup, "opacity", 0.0);
            handle.animate_popup(
                popup,
                Motion {
                    property: "x",
                    to: rect.x,
                    seconds: HISTORY_SLIDE.as_secs_f64(),
                    delay: 0.0,
                    curve: Curve::InOutCubic,
                },
            );
            handle.animate_popup(
                popup,
                Motion {
                    property: "opacity",
                    to: 1.0,
                    seconds: HISTORY_FADE_IN.as_secs_f64(),
                    delay: 0.0,
                    curve: Curve::OutCubic,
                },
            );
        }
        core.history = Some(History {
            popup,
            view,
            height: 120.0,
            closing: false,
        });
        let backend = core.backend.clone();
        drop(core);
        backend.out(Out::History(true));
        if !archived.is_empty() {
            self.apply(archived, now);
        }
    }

    fn history_measured(&self, height: f64) {
        let mut core = self.core.borrow_mut();
        let (Some(handle), Some(history)) = (core.handle.clone(), core.history.as_mut()) else {
            return;
        };
        history.height = height;
        handle.resize_popup(history.popup, (HISTORY_WIDTH, height));
    }

    /// The host closed the history (an outside click): it only needs the hub's state to follow.
    fn history_gone(&self, now: Instant) {
        let (popup, reduced) = {
            let mut core = self.core.borrow_mut();
            let reduced = core.look.reduced;
            match core.history.take() {
                Some(history) => (history.popup, reduced),
                None => return,
            }
        };
        let _ = (popup, reduced);
        self.left_history(now);
    }

    pub fn close_history(&self, now: Instant) {
        let (handle, popup, reduced, out) = {
            let mut core = self.core.borrow_mut();
            let (Some(handle), Some(out)) = (core.handle.clone(), core.backend.output()) else {
                return;
            };
            let reduced = core.look.reduced;
            let Some(history) = core.history.as_mut().filter(|h| !h.closing) else {
                return;
            };
            history.closing = true;
            let popup = history.popup;
            if !reduced {
                core.closes.push((now + HISTORY_SLIDE, popup, true));
            }
            (handle, popup, reduced, out)
        };
        if reduced {
            handle.close_popup(popup);
            self.core.borrow_mut().history = None;
        } else {
            let x = out.x + out.width - HISTORY_WIDTH;
            handle.animate_popup(
                popup,
                Motion {
                    property: "x",
                    to: x + SLIDE,
                    seconds: HISTORY_SLIDE.as_secs_f64(),
                    delay: 0.0,
                    curve: Curve::InOutCubic,
                },
            );
            handle.animate_popup(
                popup,
                Motion {
                    property: "opacity",
                    to: 0.0,
                    seconds: HISTORY_SLIDE.as_secs_f64(),
                    delay: 0.0,
                    curve: Curve::InCubic,
                },
            );
        }
        self.left_history(now);
        self.schedule(now);
    }

    /// Leaving the history hides every toast (`NotificationSurface.qml:42-48`).
    fn left_history(&self, now: Instant) {
        self.core.borrow().backend.out(Out::History(false));
        let changes = self.core.borrow_mut().model.archive_toasts();
        self.apply(changes, now);
    }
}

#[allow(unused)]
fn _fill(_: CardFill) {}
