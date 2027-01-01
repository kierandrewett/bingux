//! The notifications hub: the model, the toasts that show it and the history centre, on the host.
//!
//! A toast is a free card of the host ([`PopupSpec::free`]): its own node, tight to the card, over the desktop with
//! nothing round it, so a click beside it reaches the window beneath. Sliding in and out and re-flowing are the
//! compositor's timed writes on the node; the expiry ring, hover and swipe are the card's own. The toasts sit in a column
//! under the bar that scrolls when it is taller than the output allows: each toast is cut to the column's viewport
//! ([`PopupSpec::clip`]) and the wheel moves them all. The history centre is one modal popup with the list in it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::embed::{EmbedContent, gaussian_shadow};
use bingux_shell_host::{
    Border, Caps, Content, Curve, Entrance, Handle, Hooks, Look, Motion, PopupId, PopupSpec, Rect,
    Rgba, Waker,
};
use bingux_ui::desktop::{CardFill, HistoryGroup, NOTIFICATION_WHEEL, PopupChrome, Swipe};
use bingux_ui::embed::{Appearance, Shared};
use bingux_ui::style::Desk;
use bingux_ui::style::desktop::NOTIFICATION_SHADOW;
use bingux_ui::theme::Tokens;

use crate::model::{Change, Entry, Incoming, Model};
use crate::motion::Shown;
use crate::view::{COLUMN_FADE, column_fade};
use crate::view::{
    Cmd, HistoryView, Measured, Sink, ToastView, Wheel, card_data, history_root, toast_root,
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
/// The room under the last toast of the column (`NotificationStack.bottomInset`).
const BOTTOM_INSET: f64 = 16.0;
/// What the column leaves of the output's height: the bar and its gap above, `Theme.padding` below.
const STACK_ROOM: f64 = 52.0;
/// How long the column takes to get to where the wheel sent it. How far a notch sends it is the list's own rule,
/// [`NOTIFICATION_WHEEL`].
pub const WHEEL_MOTION: Duration = Duration::from_millis(110);

/// Who has the cards put away. Either one alone does it, and they come back when both are done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The capture selector is open (`shell.qml:163`, `inputSuspended: captureTool.opened`).
    Capture,
    /// The session is covered, locked or failed safe: anything but `unlocked`.
    Lock,
}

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
    /// What [`Hub::senders`] would answer changed: the dock's badges and menus.
    SendersChanged,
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
    /// Whether a click on the card of `entry` can raise a window of its application or start the application, so that a
    /// card with no default action of its own still does something.
    fn can_activate(&self, entry: &Entry) -> bool;
    /// Gives the keyboard focus to a window of the application of `entry` and raises it; whether there was one.
    fn raise(&self, entry: &Entry) -> bool;
    /// Starts the application of `entry`; whether it is known.
    fn launch(&self, entry: &Entry) -> bool;
}

/// How the shell's motion is: the compositor's reduced-motion setting and the renderer's palette are known when the first
/// card is made.
#[derive(Clone, Copy, Debug, Default)]
pub struct Motion_ {
    pub reduced: bool,
    pub flat: bool,
}

/// What the user and the clock are doing to a toast. A toast moves between these and nowhere else: pressing on it holds it
/// (from `Shown`, or from `Dismissing`, which takes the dismissal back), letting go dismisses it or lets it slide back to
/// `Shown`, the close button dismisses it, and archiving it (expiry, Do Not Disturb, the history opening) makes it `Leaving`
/// from any of them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// On screen: sliding in, or in its place.
    Shown,
    /// The pointer has hold of it. `grabbed` is how far to the right of its place it was when the pointer took hold.
    Held { grabbed: f32, swiping: bool },
    /// The user dismissed it: it slides out, and the model archives it at `until`.
    Dismissing { until: Instant },
    /// Archived: it slides out and the popup is closed.
    Leaving,
}

struct Toast {
    key: String,
    popup: PopupId,
    view: Shared<ToastView>,
    height: f64,
    /// Its card has been drawn once: `height` is its own, and the host has begun its entrance with that picture.
    measured: bool,
    /// Its top in the column, once placed: the first toast is at 0.
    pos: f64,
    /// Where its top is on the output (the bar, then the column, less what the column is scrolled), once placed.
    y: Option<f64>,
    phase: Phase,
    /// How far to the right of its place the card is held, or was let go: what the card is told, so that the pointer is
    /// measured from it.
    offset: f32,
    /// Where the card is drawn on x, in global pixels.
    x: Shown,
    /// Its share of the column's bottom fade, as its view has it.
    fade: Option<(f32, f32)>,
}

impl Toast {
    /// Whether it is part of the column: every phase but `Leaving`.
    fn staying(&self) -> bool {
        self.phase != Phase::Leaving
    }

    /// When the model archives it, if the user dismissed it.
    fn dismissal(&self) -> Option<Instant> {
        match self.phase {
            Phase::Dismissing { until } => Some(until),
            _ => None,
        }
    }
}

struct History {
    popup: PopupId,
    view: Shared<HistoryView>,
    height: f64,
    closing: bool,
    /// The compositor has given the popup the keyboard. Until then it is only asked for: the host makes the popup in its next
    /// turn, and the compositor answers the write that gives it the keyboard a few frames after that, so a key pressed before
    /// goes to whatever else has the keyboard and is lost.
    ready: bool,
}

impl Core {
    fn suspended(&self) -> bool {
        self.held.iter().any(|held| *held)
    }
}

struct Core {
    model: Model,
    handle: Option<Handle>,
    /// Asks the host for a turn: what the hub asks of it from outside a turn (a notification arriving, an export) waits in its
    /// queue until the host runs one.
    waker: Option<Waker>,
    backend: Rc<dyn Backend>,
    toasts: Vec<Toast>,
    history: Option<History>,
    expanded: HashSet<String>,
    closes: Vec<(Instant, PopupId, bool)>,
    next_ring: Option<Instant>,
    look: Motion_,
    appearance: Appearance,
    /// Whether a click on a card does something, by key: refreshed when the cards change and when the pointer comes over one.
    clickable: HashMap<String, bool>,
    /// How far the column of toasts is scrolled: where its top will be once the wheel's motion ends.
    scroll: f64,
    /// The rectangle the toasts are cut to, as last told to the host.
    clip: Option<Rect>,
    /// "Clear all" was pressed: when the cards have slid out and are removed.
    clearing_until: Option<Instant>,
    /// What [`Hub::senders`] answered when the senders last heard of a change.
    senders_told: String,
    /// Who has the cards put away, by [`Hold`]: they are hidden and take no input (`NotificationSurface.qml:54-63`,
    /// `inputSuspended`). They keep their state and their time.
    held: [bool; 2],
    /// What the dock keeps clear under the history, from the dock's edge.
    dock: f64,
    me: std::rc::Weak<Hub>,
}

/// The hub. Clone the `Rc`.
pub struct Hub {
    core: RefCell<Core>,
}

fn colour(bytes: [u8; 4]) -> Rgba {
    Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3])
}

/// A toast's node effects: the 16 px corner, the two outlines and the soft shadow under it, in the scheme and accent of
/// `appearance` and the palette the renderer allows. A toast keeps its node in it as the appearance changes.
pub fn toast_look(appearance: &Appearance, caps: &Caps) -> Look {
    let flat = !caps.program;
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    let tokens = if flat { tokens.flat_desktop() } else { tokens };
    let chrome = PopupChrome::of(&tokens);
    Look {
        radius: f64::from(Desk::NOTIFICATION_RADIUS),
        background: None,
        shadows: if flat || chrome.shadows.is_empty() {
            Vec::new()
        } else {
            vec![gaussian_shadow(&NOTIFICATION_SHADOW)]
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
                waker: None,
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
                clickable: HashMap::new(),
                scroll: 0.0,
                clip: None,
                clearing_until: None,
                senders_told: crate::senders::answer(&[], &|_| false),
                held: [false; 2],
                dock: Edge::absent().popup_inset(),
                me: me.clone(),
            }),
        })
    }

    /// Asks the host for a turn, so that what was just queued for it is served now: these entry points are called from the
    /// notification service, a timer and exports, none of which runs inside a host turn.
    fn wake(&self) {
        if let Some(waker) = &self.core.borrow().waker {
            waker.wake();
        }
    }

    /// The popups of the toasts that are not leaving, newest first.
    pub fn toast_popups(&self) -> Vec<PopupId> {
        self.core
            .borrow()
            .toasts
            .iter()
            .filter(|t| t.staying())
            .map(|t| t.popup)
            .collect()
    }

    /// The host is up: cards can be opened.
    pub fn install(&self, handle: Handle, waker: Waker, caps: &Caps) {
        {
            let mut core = self.core.borrow_mut();
            core.handle = Some(handle);
            core.waker = Some(waker);
            core.look.flat = !caps.program;
            core.look.reduced |= caps.reduced_motion || !caps.program;
        }
        self.show_missing(Instant::now());
    }

    /// An output came, went or changed: the toasts that had no output when they arrived are made now, and the ones on screen
    /// follow the output's right edge.
    pub fn outputs_changed(&self, now: Instant) {
        self.show_missing(now);
        self.insets_changed();
    }

    /// Makes the popups of the toasts the model holds that have none yet, oldest first so that the newest ends on top.
    fn show_missing(&self, now: Instant) {
        let keys: Vec<String> = {
            let core = self.core.borrow();
            if core.handle.is_none() || core.backend.output().is_none() {
                return;
            }
            core.model
                .toasts()
                .iter()
                .filter(|e| !core.toasts.iter().any(|t| t.key == e.key))
                .map(|e| e.key.clone())
                .collect()
        };
        if keys.is_empty() {
            return;
        }
        for key in keys.iter().rev() {
            self.show_toast(key, now);
        }
        self.relayout();
        self.schedule(now);
    }

    pub fn restore(&self, text: &str) {
        let mut core = self.core.borrow_mut();
        core.model.restore(crate::model::decode(text));
        let count = core.model.entries.len();
        core.backend.out(Out::Count(count));
        drop(core);
        self.tell_senders();
    }

    /// What the history holds, by sender: the answer of the per-app export (`senders`).
    pub fn senders(&self) -> String {
        let core = self.core.borrow();
        crate::senders::answer(&core.model.entries, &|entry| {
            core.clickable.get(&entry.key).copied().unwrap_or(false)
        })
    }

    /// Every card of the history, whole: the answer of `notifications::list`.
    pub fn list(&self) -> String {
        crate::senders::list(&self.core.borrow().model.entries)
    }

    /// The history's entry that the card named `id` in the answer of [`Hub::senders`] is.
    fn key_of_card(&self, id: i64) -> Option<String> {
        self.core
            .borrow()
            .model
            .entries
            .iter()
            .find(|entry| crate::senders::card_id(entry) == id)
            .map(|entry| entry.key.clone())
    }

    /// `bingux.notifications.dismiss`: the card named `id` goes, as its close button makes it go. `false` when the history holds
    /// no such card.
    pub fn dismiss_card(&self, id: i64, now: Instant) -> bool {
        let Some(key) = self.key_of_card(id) else {
            return false;
        };
        self.wake();
        self.command(Cmd::Dismiss(key), false, now);
        true
    }

    /// `bingux.notifications.invoke`: the card named `id` is clicked (`default`: its application's window is raised, or the
    /// application started, and the sender told) or its button `action` is pressed. `false` when the history holds no such card,
    /// or the sender no longer holds the notification, so a button does nothing.
    pub fn invoke_card(&self, id: i64, action: &str, now: Instant) -> bool {
        let Some(key) = self.key_of_card(id) else {
            return false;
        };
        self.wake();
        if action == "default" {
            return self.activate(&key, now);
        }
        let open = self
            .core
            .borrow()
            .model
            .get(&key)
            .is_some_and(|entry| entry.id.is_some() && entry.open);
        if open {
            self.command(Cmd::Action(key, action.to_owned()), false, now);
        }
        open
    }

    /// Tells the rest of the shell when [`Hub::senders`] answers something other than it did the last time it was told.
    fn tell_senders(&self) {
        let now = self.senders();
        let mut core = self.core.borrow_mut();
        if core.senders_told == now {
            return;
        }
        core.senders_told = now;
        let backend = core.backend.clone();
        drop(core);
        backend.out(Out::SendersChanged);
    }

    pub fn count(&self) -> usize {
        self.core.borrow().model.entries.len()
    }

    /// Whether the history is open: its popup is up and has the keyboard, so Escape closes it. It is not while the popup is only
    /// asked for (the host makes it in its next turn), and not once it is closing.
    pub fn history_open(&self) -> bool {
        self.core
            .borrow()
            .history
            .as_ref()
            .is_some_and(|h| h.ready && !h.closing)
    }

    /// Whether the history was asked for and is not on its way out: what a second request to open it, or a toggle, goes by.
    fn history_requested(&self) -> bool {
        self.core
            .borrow()
            .history
            .as_ref()
            .is_some_and(|h| !h.closing)
    }

    pub fn do_not_disturb(&self) -> bool {
        self.core.borrow().model.do_not_disturb
    }

    /// The capture selector came or went (`shell.qml:163`: `inputSuspended: captureTool.opened`), or the session's lock did. While
    /// either holds the cards, the toasts and the history are neither drawn nor hit (`NotificationSurface.qml:54-55`,
    /// `visible: !inputSuspended && ...`); what they held is as it was when the last hold lets go, and a notification that
    /// arrives meanwhile is kept and hidden the same way. The toasts' deadlines are absolute times and run on while they are
    /// hidden, as the QML's `Date.now()` ones do (`NotificationState.qml:435-444`): a toast whose time passes meanwhile goes
    /// to the history, and one that is still running shows again.
    pub fn set_suspended(&self, by: Hold, on: bool) {
        let mut core = self.core.borrow_mut();
        let before = core.suspended();
        core.held[by as usize] = on;
        let now = core.suspended();
        if before == now {
            return;
        }
        if let Some(handle) = core.handle.clone() {
            for popup in core
                .toasts
                .iter()
                .map(|t| t.popup)
                .chain(core.history.iter().map(|h| h.popup))
            {
                handle.set_popup_visible(popup, !now);
            }
        }
        drop(core);
        self.wake();
    }

    /// Whether the capture selector or the lock has the cards put away.
    pub fn suspended(&self) -> bool {
        self.core.borrow().suspended()
    }

    /// The user has been idle for two minutes, or is back: what arrives while they are away stays on screen.
    pub fn set_away(&self, away: bool) {
        self.core.borrow_mut().model.set_away(away);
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

    /// Where the card of the toast `key` is drawn on x at `now`, in global pixels: what a press on it starts from while a motion
    /// plays on it (see [`crate::motion`]).
    pub fn shown_x(&self, key: &str, now: Instant) -> Option<f64> {
        let core = self.core.borrow();
        core.toasts
            .iter()
            .find(|t| t.key == key)
            .map(|t| t.x.at(now))
    }

    /// Each toast's share of the column's bottom fade, as `(shift, strength)` (see [`column_fade`]), in the order the toasts sit on the
    /// screen from the top.
    pub fn toast_fades(&self) -> Vec<Option<(f32, f32)>> {
        let core = self.core.borrow();
        let mut shown: Vec<_> = core.toasts.iter().filter(|t| t.staying()).collect();
        shown.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        shown.into_iter().map(|t| t.fade).collect()
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.core.borrow().model.entries.clone()
    }

    // ---- what comes in ----------------------------------------------------------------------------------------------

    pub fn received(&self, incoming: Incoming, received_ms: i64, now: Instant) {
        self.wake();
        let changes = self
            .core
            .borrow_mut()
            .model
            .received(incoming, received_ms, now);
        self.apply(changes, now);
    }

    pub fn closed(&self, id: u32, expired: bool, now: Instant) {
        self.wake();
        let changes = self.core.borrow_mut().model.closed(id, expired);
        self.apply(changes, now);
    }

    pub fn set_do_not_disturb(&self, on: bool, now: Instant) {
        self.wake();
        let changes = self.core.borrow_mut().model.set_do_not_disturb(on);
        self.core.borrow().backend.out(Out::DoNotDisturb(on));
        self.apply(changes, now);
    }

    pub fn dismiss_all(&self, now: Instant) {
        self.wake();
        let (ids, changes) = {
            let mut core = self.core.borrow_mut();
            core.clearing_until = None;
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

    /// "Clear all": the cards slide out, and are removed when they are gone.
    fn clear_all(&self, now: Instant) {
        {
            let mut core = self.core.borrow_mut();
            if core.model.entries.is_empty() || core.clearing_until.is_some() {
                return;
            }
            if !core.look.reduced {
                core.clearing_until = Some(now + TOAST_MOTION);
            }
        }
        if self.core.borrow().clearing_until.is_none() {
            self.dismiss_all(now);
            return;
        }
        self.refresh_history();
        self.schedule(now);
    }

    // ---- toasts -----------------------------------------------------------------------------------------------------

    /// Whether a click on `entry`'s card does something: the sender's default action, or a window to raise, or an
    /// application to start.
    fn clickable_of(core: &Core, entry: &Entry) -> bool {
        entry.default_action || core.backend.can_activate(entry)
    }

    fn refresh_clickable(&self) {
        let mut core = self.core.borrow_mut();
        let fresh: HashMap<String, bool> = core
            .model
            .entries
            .iter()
            .map(|e| (e.key.clone(), Self::clickable_of(&core, e)))
            .collect();
        core.clickable = fresh;
    }

    fn apply(&self, changes: Vec<Change>, now: Instant) {
        self.refresh_clickable();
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
        self.relayout();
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
        self.tell_senders();
        backend.persist(text);
        self.schedule(now);
    }

    fn toast_view(core: &Core, entry: &Entry, offset: f32, now: Instant) -> ToastView {
        ToastView {
            key: entry.key.clone(),
            data: card_data(
                entry,
                core.clickable.get(&entry.key).copied().unwrap_or(false),
            ),
            elapsed: entry.elapsed(now),
            offset,
            flat: core.look.flat,
            fade: core
                .toasts
                .iter()
                .find(|toast| toast.key == entry.key)
                .and_then(|toast| toast.fade),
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
            if let Some(view) = Self::toast_view_of(&core, key, offset, now) {
                core.toasts[at].view.set(view);
            }
            return;
        }
        // A toast that arrives when there is no output to put it on (the session is still starting, or the output is being made
        // again) is made when one comes: `outputs_changed`.
        let (Some(handle), Some(_)) = (core.handle.clone(), core.backend.output()) else {
            return;
        };
        let view = Shared::new(Self::toast_view(&core, &entry, 0.0, now));
        let height = Rc::new(Cell::new(0.0_f32));
        let sink = Self::sink_of(core.me.clone(), true);
        let reduced = core.look.reduced;
        let rest = Self::rest_x(&core);
        let appearance = core.appearance.clone();
        let caps = handle.caps();
        let me = core.me.clone();
        let key_owned = key.to_owned();
        let build_view = view.clone();
        let popup = {
            let build_key = key_owned.clone();
            let cell = height.clone();
            handle.open_popup_with({
                let me = me.clone();
                move || {
                    let hub = me.upgrade()?;
                    let rect = hub.toast_rect(&build_key)?;
                    let mut spec = PopupSpec::new("bingux-toast", rect, (rect.width, rect.height));
                    spec.rect = Some(rect);
                    spec.free = true;
                    spec.clip = hub.clip_now();
                    spec.keyboard = false;
                    spec.close_on_escape = false;
                    spec.entrance = (!reduced).then_some(Entrance {
                        slide_x: SLIDE,
                        from_opacity: f64::from(Desk::NOTIFICATION_ENTRANCE_OPACITY),
                        seconds: TOAST_MOTION.as_secs_f64(),
                        curve: Curve::OutCubic,
                    });
                    let mut inner = EmbedContent::new(
                        toast_root(build_view, sink, cell.clone()),
                        (rect.width as f32, rect.height as f32),
                        1.0,
                        appearance,
                    );
                    inner.follow_look(toast_look);
                    spec.look = inner.look(&caps);
                    let report_me = me.clone();
                    let report_key = build_key.clone();
                    let wheel_me = me.clone();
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
                            wheel: Wheel::Taken(Box::new(move |axis| {
                                if let Some(hub) = wheel_me.upgrade() {
                                    hub.wheel(axis);
                                }
                            })),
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
                measured: false,
                pos: 0.0,
                y: None,
                phase: Phase::Shown,
                offset: 0.0,
                x: Shown::new(if reduced { rest } else { rest + SLIDE }),
                fade: None,
            },
        );
        // The new card is cut to the whole room until the next layout narrows every card to the column.
        core.clip = None;
        if core.suspended() {
            handle.set_popup_visible(popup, false);
        }
    }

    fn toast_view_of(core: &Core, key: &str, offset: f32, now: Instant) -> Option<ToastView> {
        let entry = core.model.get(key)?;
        Some(Self::toast_view(core, entry, offset, now))
    }

    fn refresh_toast(&self, key: &str, now: Instant) {
        let core = self.core.borrow();
        if let Some(toast) = core.toasts.iter().find(|t| t.key == key)
            && let Some(view) = Self::toast_view_of(&core, key, toast.offset, now)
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

    /// Where a toast's top is on the output, in a column of the toasts that are not leaving, as scrolled now.
    fn stack_y(core: &Core, key: &str) -> f64 {
        let mut y = TOP - core.scroll;
        for toast in core.toasts.iter().filter(|t| t.staying()) {
            if toast.key == key {
                return y;
            }
            y += toast.height + GAP;
        }
        y
    }

    // ---- the column's viewport and scroll ---------------------------------------------------------------------------

    /// The height of the column of the toasts that stay and the room under it (`contentHeight`).
    fn content_height(core: &Core) -> f64 {
        let staying: Vec<&Toast> = core.toasts.iter().filter(|t| t.staying()).collect();
        let column: f64 = staying.iter().map(|t| t.height).sum::<f64>()
            + GAP * staying.len().saturating_sub(1) as f64;
        column + BOTTOM_INSET
    }

    /// What the output leaves the column below the bar.
    fn room(out: &Rect) -> f64 {
        (out.height - STACK_ROOM).max(0.0)
    }

    /// How far the column can be scrolled.
    fn max_scroll(core: &Core, out: &Rect) -> f64 {
        (Self::content_height(core) - Self::room(out)).max(0.0)
    }

    /// The rectangle the toasts are cut to: the column's viewport, 396 px wide at the output's right edge, as tall as the
    /// column up to what the output leaves it. A toast that is leaving may reach below the column.
    fn clip_rect(core: &Core, out: &Rect) -> Rect {
        let room = Self::room(out);
        let leaving = core
            .toasts
            .iter()
            .filter(|t| !t.staying())
            .map(|t| t.pos + t.height + BOTTOM_INSET - core.scroll)
            .fold(0.0_f64, f64::max);
        let height = Self::content_height(core).min(room).max(leaving.min(room));
        Rect::new(out.x + out.width - SLIDE, out.y + TOP, SLIDE, height)
    }

    /// The clip for a toast that is being made: the whole room, which the next layout narrows to the column.
    fn clip_now(&self) -> Option<Rect> {
        let out = self.core.borrow().backend.output()?;
        Some(Rect::new(
            out.x + out.width - SLIDE,
            out.y + TOP,
            SLIDE,
            Self::room(&out),
        ))
    }

    /// The wheel turned over a toast by `axis` (positive down): the column scrolls, a notch at a time.
    pub fn wheel(&self, axis: f64) {
        {
            let mut core = self.core.borrow_mut();
            let Some(out) = core.backend.output() else {
                return;
            };
            let max = Self::max_scroll(&core, &out);
            let next = (core.scroll
                + NOTIFICATION_WHEEL.units_for_notches(bingux_shell_host::content::notches(axis)))
            .clamp(0.0, max);
            if (next - core.scroll).abs() < f64::EPSILON {
                return;
            }
            core.scroll = next;
        }
        self.relayout_with(WHEEL_MOTION);
    }

    /// The toast's card turned out `height` tall.
    fn measured(&self, key: &str, height: f64) {
        let now = Instant::now();
        {
            let mut core = self.core.borrow_mut();
            let rest = Self::rest_x(&core);
            let reduced = core.look.reduced;
            let (handle, placed) = (core.handle.clone(), core.backend.output().is_some());
            let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key) else {
                return;
            };
            toast.height = height;
            if !std::mem::replace(&mut toast.measured, true) && !reduced && toast.staying() {
                // The host plays the entrance with the picture that reported this height.
                toast.x.started(
                    rest + SLIDE,
                    rest,
                    now,
                    TOAST_MOTION.as_secs_f64(),
                    Curve::OutCubic,
                );
            }
            let popup = toast.popup;
            if let (Some(handle), true) = (handle, placed) {
                handle.resize_popup(popup, (CARD, height));
            }
        }
        self.relayout();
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
        let rest = out.x + out.width - CARD - EDGE_GAP;
        let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key && t.staying()) else {
            return;
        };
        // A card the user dismissed has slid out already.
        let slid_out = toast.dismissal().is_some();
        toast.phase = Phase::Leaving;
        let popup = toast.popup;
        if reduced || slid_out {
            handle.close_popup(popup);
            core.closes.push((now, popup, false));
            return;
        }
        // From where it is drawn: a toast that goes while it slides in turns round where it is.
        let to = rest + SLIDE + f64::from(toast.offset);
        toast
            .x
            .play(to, now, TOAST_MOTION.as_secs_f64(), Curve::OutCubic);
        handle.animate_popup(
            popup,
            Motion {
                property: "x",
                to,
                seconds: TOAST_MOTION.as_secs_f64(),
                delay: 0.0,
                curve: Curve::OutCubic,
            },
        );
        core.closes.push((now + TOAST_MOTION, popup, true));
    }

    /// Where a toast's top left is on the output's right edge, in global pixels.
    fn rest_x(core: &Core) -> f64 {
        core.backend
            .output()
            .map_or(0.0, |out| out.x + out.width - CARD - EDGE_GAP)
    }

    /// The user dismissed a toast (the close button, a swipe past the distance): it slides out from where it is drawn, and
    /// the model archives it when it is gone (`dismissAnimated` and `completeDismissal`), so the others move up only then, and a
    /// press on it before that takes it back.
    fn dismiss_toast(&self, key: &str, now: Instant) {
        let slid = {
            let mut core = self.core.borrow_mut();
            let reduced = core.look.reduced;
            let rest = Self::rest_x(&core);
            let handle = core.handle.clone();
            let found = core
                .toasts
                .iter()
                .position(|t| t.key == key && t.staying() && t.dismissal().is_none());
            match (found, handle) {
                (Some(at), Some(handle)) if !reduced => {
                    let toast = &mut core.toasts[at];
                    let to = rest + SLIDE + f64::from(toast.offset);
                    toast.phase = Phase::Dismissing {
                        until: now + TOAST_MOTION,
                    };
                    toast
                        .x
                        .play(to, now, TOAST_MOTION.as_secs_f64(), Curve::OutCubic);
                    handle.animate_popup(
                        toast.popup,
                        Motion {
                            property: "x",
                            to,
                            seconds: TOAST_MOTION.as_secs_f64(),
                            delay: 0.0,
                            curve: Curve::OutCubic,
                        },
                    );
                    core.model.set_paused(key, true, now);
                    Some(true)
                }
                (None, _) => None,
                _ => Some(false),
            }
        };
        match slid {
            Some(true) => self.schedule(now),
            Some(false) => {
                let changes = self.core.borrow_mut().model.archive(key);
                self.apply(changes, now);
            }
            None => {}
        }
    }

    /// The dismissed toast has slid out: it goes to the history.
    fn finish_dismissal(&self, key: &str, now: Instant) {
        let changes = self.core.borrow_mut().model.archive(key);
        self.apply(changes, now);
    }

    /// The room a sidebar leaves changed: the toasts move into what is left, and the column's clip with them.
    pub fn insets_changed(&self) {
        {
            let now = Instant::now();
            let mut core = self.core.borrow_mut();
            if let (Some(handle), Some(out)) = (core.handle.clone(), core.backend.output()) {
                let rest = out.x + out.width - CARD - EDGE_GAP;
                for toast in core.toasts.iter_mut().filter(|toast| toast.staying()) {
                    let to = rest + f64::from(toast.offset);
                    if toast.x.playing(now) {
                        toast
                            .x
                            .play(to, now, REFLOW_MOTION.as_secs_f64(), Curve::OutCubic);
                        handle.animate_popup(
                            toast.popup,
                            Motion {
                                property: "x",
                                to,
                                seconds: REFLOW_MOTION.as_secs_f64(),
                                delay: 0.0,
                                curve: Curve::OutCubic,
                            },
                        );
                    } else {
                        toast.x.put(to);
                        handle.set_popup_number(toast.popup, "x", to);
                    }
                }
            }
        }
        self.relayout();
    }

    /// Moves the toasts that stay to where the column puts them.
    fn relayout(&self) {
        self.relayout_with(REFLOW_MOTION);
    }

    /// Moves the toasts that stay to where the column puts them, taking `motion` to get there.
    fn relayout_with(&self, motion: Duration) {
        let mut core = self.core.borrow_mut();
        let Some(handle) = core.handle.clone() else {
            return;
        };
        let Some(out) = core.backend.output() else {
            return;
        };
        let reduced = core.look.reduced;
        // The column shrinks and grows; the view never scrolls past its ends.
        let max = Self::max_scroll(&core, &out);
        core.scroll = core.scroll.clamp(0.0, max);
        let scroll = core.scroll;
        // A card whose height is not known yet is laid out as a guess: the cards under it wait for its own height, so that they
        // move once, to where they stay.
        let settled = core
            .toasts
            .iter()
            .filter(|t| t.staying())
            .all(|t| t.measured);
        let mut pos = 0.0;
        let mut plan = Vec::new();
        for toast in core.toasts.iter().filter(|t| t.staying()) {
            plan.push((toast.key.clone(), toast.popup, pos, toast.y));
            pos += toast.height + GAP;
        }
        for (key, popup, pos, placed) in plan {
            let to = TOP + pos - scroll;
            let moved = settled && placed.is_some_and(|at| (at - to).abs() >= 0.5);
            if moved && reduced {
                handle.set_popup_number(popup, "y", out.y + to);
            } else if moved {
                handle.animate_popup(
                    popup,
                    Motion {
                        property: "y",
                        to: out.y + to,
                        seconds: motion.as_secs_f64(),
                        delay: 0.0,
                        curve: Curve::OutCubic,
                    },
                );
            }
            if let Some(toast) = core.toasts.iter_mut().find(|t| t.key == key) {
                toast.pos = pos;
                if placed.is_none() || moved {
                    toast.y = Some(to);
                }
            }
        }
        Self::refresh_fades(&mut core, &out);
        let clip = Self::clip_rect(&core, &out);
        if core.clip != Some(clip) {
            core.clip = Some(clip);
            for toast in &core.toasts {
                handle.set_popup_clip(toast.popup, clip);
            }
        }
    }

    /// Gives each card its share of the column's bottom fade while the column goes on below the viewport. `flat` (the software
    /// renderer) draws none, as the QML's `layer.enabled` does.
    fn refresh_fades(core: &mut Core, out: &Rect) {
        let remaining = Self::max_scroll(core, out) - BOTTOM_INSET - core.scroll;
        let strength = if core.look.flat {
            0.0
        } else {
            (remaining / COLUMN_FADE).clamp(0.0, 1.0)
        };
        let viewport_bottom = TOP + Self::room(out);
        let places: Vec<(String, f64, f64)> = core
            .toasts
            .iter()
            .filter(|t| t.staying())
            .map(|t| (t.key.clone(), TOP + t.pos - core.scroll, t.height))
            .collect();
        for (key, top, height) in places {
            let fade = column_fade(top, height, viewport_bottom, strength);
            let Some(index) = core.toasts.iter().position(|t| t.key == key) else {
                continue;
            };
            if core.toasts[index].fade == fade {
                continue;
            }
            core.toasts[index].fade = fade;
            let mut view = core.toasts[index].view.get();
            view.fade = fade;
            core.toasts[index].view.set(view);
        }
    }

    // ---- the clock --------------------------------------------------------------------------------------------------

    /// Runs what is due: expiry, closing popups, the ring, "Clear all".
    pub fn advance(&self, now: Instant) {
        self.wake();
        let finished: Vec<String> = self
            .core
            .borrow()
            .toasts
            .iter()
            .filter(|t| t.dismissal().is_some_and(|at| at <= now))
            .map(|t| t.key.clone())
            .collect();
        for key in finished {
            self.finish_dismissal(&key, now);
        }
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
        let cleared = self
            .core
            .borrow()
            .clearing_until
            .is_some_and(|at| at <= now);
        if cleared {
            self.dismiss_all(now);
        }
        self.repaint_rings(now);
        self.schedule(now);
    }

    fn repaint_rings(&self, now: Instant) {
        let core = self.core.borrow();
        for toast in core.toasts.iter().filter(|t| t.staying()) {
            if let Some(view) = Self::toast_view_of(&core, &toast.key, toast.offset, now) {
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
            core.toasts.iter().filter_map(Toast::dismissal).min(),
            core.clearing_until,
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
                {
                    let mut core = self.core.borrow_mut();
                    core.model.set_paused(&key, inside, now);
                    if inside && let Some(entry) = core.model.get(&key).cloned() {
                        let clickable = Self::clickable_of(&core, &entry);
                        core.clickable.insert(key.clone(), clickable);
                    }
                }
                if inside {
                    self.refresh_toast(&key, now);
                }
                self.schedule(now);
            }
            Cmd::Activate(key) => {
                self.activate(&key, now);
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
                    self.dismiss_toast(&key, now);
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
            Cmd::Clear => self.clear_all(now),
        }
    }

    /// A click on a card (`NotificationState.activate`): with a default action the application's window is raised and the
    /// sender told; without one a window of the application is raised, or the application started, and the toast goes to
    /// the history. The history centre closes. Whether the click did anything.
    fn activate(&self, key: &str, now: Instant) -> bool {
        let Some(entry) = self.core.borrow().model.get(key).cloned() else {
            return false;
        };
        let backend = self.core.borrow().backend.clone();
        let done = if entry.default_action
            && let Some(id) = entry.id
        {
            backend.raise(&entry);
            backend.invoke(id, "default");
            true
        } else if backend.raise(&entry) || backend.launch(&entry) {
            let changes = self.core.borrow_mut().model.archive(key);
            self.apply(changes, now);
            true
        } else {
            false
        };
        if done {
            self.close_history(now);
        }
        done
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

    /// What the pointer does to a toast's card (`NotificationStack.qml`'s `interruptMotion`, drag handler and `snapBack`):
    /// pressing on it stops whatever motion plays on it where it is drawn, swiping moves it with the pointer from there, and
    /// letting go dismisses it past [`bingux_ui::desktop::DISMISS_DISTANCE`] and slides it back to its place short of it.
    fn swipe(&self, key: &str, swipe: Swipe, now: Instant) {
        let mut core = self.core.borrow_mut();
        let (Some(handle), Some(out)) = (core.handle.clone(), core.backend.output()) else {
            return;
        };
        let rest = out.x + out.width - CARD - EDGE_GAP;
        let reduced = core.look.reduced;
        let Some(at) = core.toasts.iter().position(|t| t.key == key && t.staying()) else {
            return;
        };
        let popup = core.toasts[at].popup;
        match swipe {
            Swipe::Pressed => {
                let shown = core.toasts[at].x.at(now);
                let toast = &mut core.toasts[at];
                toast.offset = (shown - rest).max(0.0) as f32;
                toast.phase = Phase::Held {
                    grabbed: toast.offset,
                    swiping: false,
                };
                toast.x.put(shown);
                handle.set_popup_number(popup, "x", shown);
                core.model.set_paused(key, true, now);
                drop(core);
            }
            Swipe::Moved(offset) => {
                let toast = &mut core.toasts[at];
                let grabbed = match toast.phase {
                    Phase::Held { grabbed, .. } => grabbed,
                    _ => 0.0,
                };
                toast.phase = Phase::Held {
                    grabbed,
                    swiping: true,
                };
                toast.offset = offset;
                let to = rest + f64::from(offset);
                toast.x.put(to);
                handle.set_popup_number(popup, "x", to);
                core.model.set_paused(key, true, now);
                drop(core);
            }
            Swipe::Released => {
                let toast = &mut core.toasts[at];
                let (grabbed, swiped) = match toast.phase {
                    Phase::Held { grabbed, swiping } => (grabbed, swiping),
                    _ => (0.0, false),
                };
                toast.phase = Phase::Shown;
                let offset = toast.offset;
                let pulled_back = grabbed > 0.0 && offset < grabbed;
                core.model.set_paused(key, false, now);
                if swiped && !pulled_back && offset >= bingux_ui::desktop::DISMISS_DISTANCE {
                    drop(core);
                    self.dismiss_toast(key, now);
                } else {
                    let toast = &mut core.toasts[at];
                    toast.offset = 0.0;
                    if reduced {
                        toast.x.put(rest);
                        handle.set_popup_number(popup, "x", rest);
                    } else if (toast.x.at(now) - rest).abs() > 0.5 {
                        toast
                            .x
                            .play(rest, now, TOAST_MOTION.as_secs_f64(), Curve::OutCubic);
                        handle.animate_popup(
                            popup,
                            Motion {
                                property: "x",
                                to: rest,
                                seconds: TOAST_MOTION.as_secs_f64(),
                                delay: 0.0,
                                curve: Curve::OutCubic,
                            },
                        );
                    }
                    drop(core);
                }
            }
        }
        self.refresh_toast(key, now);
    }

    // ---- the history centre -----------------------------------------------------------------------------------------

    /// The tallest the history's list grows before it scrolls (`NotificationHistoryPopup.listHeight`): 80 % of the output
    /// less the bar and the button, and what the output leaves above the dock.
    fn history_max_list(core: &Core) -> f32 {
        let Some(out) = core.backend.output() else {
            return 0.0;
        };
        let list = (out.height * 0.8 - 40.0).min(out.height - core.dock - 8.0 - TOP - 40.0);
        list.max(0.0) as f32
    }

    /// The tallest the history's list grows now, as the card scrolls past it.
    pub fn history_limit(&self) -> f32 {
        Self::history_max_list(&self.core.borrow())
    }

    /// The dock's edge changed (`bingux_shell_host::dock_edge`): the history keeps clear of what it says, also while it is open.
    pub fn follow_dock(&self, edge: &Edge) {
        let inset = edge.popup_inset();
        if std::mem::replace(&mut self.core.borrow_mut().dock, inset) != inset {
            self.refresh_history();
        }
    }

    fn history_view(core: &Core) -> HistoryView {
        let groups = core
            .model
            .groups()
            .into_iter()
            .map(|(key, cards)| HistoryGroup {
                expanded: core.expanded.contains(&key),
                key,
                cards: cards
                    .iter()
                    .map(|e| {
                        (
                            e.key.clone(),
                            card_data(e, core.clickable.get(&e.key).copied().unwrap_or(false)),
                        )
                    })
                    .collect(),
            })
            .collect();
        HistoryView {
            groups,
            max_list: Self::history_max_list(core),
            clearing: core.clearing_until.is_some(),
            flat: core.look.flat,
        }
    }

    fn refresh_history(&self) {
        let core = self.core.borrow();
        if let Some(history) = &core.history {
            history.view.set(Self::history_view(&core));
        }
    }

    pub fn toggle_history(&self, now: Instant) {
        if self.history_requested() {
            self.close_history(now)
        } else {
            self.open_history(now)
        }
    }

    pub fn open_history(&self, now: Instant) {
        self.wake();
        if self.history_requested() {
            return;
        }
        let archived = self.core.borrow_mut().model.archive_toasts();
        self.refresh_clickable();
        let mut core = self.core.borrow_mut();
        let (Some(handle), Some(out)) = (core.handle.clone(), core.backend.output()) else {
            return;
        };
        let view = Shared::new(Self::history_view(&core));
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
        let asked_as = Rc::new(Cell::new(None::<PopupId>));
        let ready_as = asked_as.clone();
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
                let ready_me = me.clone();
                spec.hooks = Hooks {
                    on_keyboard: Some(Rc::new(move || {
                        if let (Some(hub), Some(popup)) = (ready_me.upgrade(), ready_as.get()) {
                            hub.history_ready(popup);
                        }
                    })),
                    on_dismiss: Some(Rc::new(move || {
                        if let Some(hub) = dismiss_me.upgrade() {
                            hub.history_gone(Instant::now());
                        }
                    })),
                    ..Hooks::default()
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
                        wheel: Wheel::Tree,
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
        asked_as.set(Some(popup));
        if core.suspended() {
            handle.set_popup_visible(popup, false);
        }
        core.history = Some(History {
            popup,
            view,
            height: 120.0,
            closing: false,
            ready: false,
        });
        let backend = core.backend.clone();
        drop(core);
        backend.out(Out::History(true));
        if !archived.is_empty() {
            self.apply(archived, now);
        }
    }

    /// The compositor gave the history's popup the keyboard (`Hooks::on_keyboard`).
    fn history_ready(&self, popup: PopupId) {
        if let Some(history) = self
            .core
            .borrow_mut()
            .history
            .as_mut()
            .filter(|h| h.popup == popup)
        {
            history.ready = true;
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
        let taken = self.core.borrow_mut().history.take();
        if taken.is_some() {
            self.left_history(now);
        }
    }

    pub fn close_history(&self, now: Instant) {
        self.wake();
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
