//! The plugin: the card, what opens it, the services behind it and the answers to what it asks.
//!
//! The card is a popup of the host on the overlay band, opened under the control the bar names in a `bingux.panel.request`. It
//! is one embed root whose height follows its content: the root reports how tall it turned out and the plugin resizes the
//! popup. The card is on the output the bar is on (`design/shell.md`, "Decisions").

mod hosted;

use std::cell::{Cell, RefCell};
use std::process::{Child, Stdio};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bingux_shell_host::Say;
use bingux_shell_host::dock_edge::{self, Edge};
use bingux_shell_host::embed::{EmbedContent, menu_look};
use bingux_shell_host::{
    Attach, Band, Caps, Content, Cursor, Curve, Damage, Frame, Handle, Hooks, Input, Motion, Nid,
    Placeholder, PopupId, PopupMotion, PopupSpec, Rect, Rgba, Size, Stop, SurfaceSpec, Waker,
};
use bingux_ui::desktop::{desktop_scope, flat_desktop_scope};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::{DeskPaint, Paint, Tw, bg, clip};
use gnoblin::services::Val;
use gnoblin::services::audio::AudioDevice;
use gnoblin::tree::schema::gnoblin::session;
use gnoblin::{Gnoblin, Host, LogLevel, Subscription};

use bingux_shell_host::panels;

use crate::events::{self, Action};
use crate::model::{Hub, Model, Page, SessionAction};
use crate::placement;
use crate::prefs;
use crate::sources::{self, Services, Sources};
use crate::ui::{Actions, CompactMediaAction, Ctx, Root};
use crate::work::{self, Change, Tx};

/// How often the network link is read (`SystemIndicators.qml:171`).
const LINK_EVERY: Duration = Duration::from_secs(5);
/// How often the card looks at its timers while it is open: the optional tiles' services (`tick`, 4 s), the network page (`Timer`,
/// 10 s) and the media position (1 s) are read on multiples of it.
const POLL_MS: u32 = 1000;
/// How often the optional tiles' services are read while the card is open (`tick`, 4 s).
const CONTROLS_EVERY: Duration = Duration::from_secs(4);
/// How often the network page reads again while it is open (`Timer`, 10 s).
const NETWORK_EVERY: Duration = Duration::from_secs(10);
/// How often the media position is read while the card is open and something plays.
const MEDIA_EVERY: Duration = Duration::from_secs(1);
/// How often the open card reads Bluetooth again, so the tile follows an adapter that appears, goes or changes.
const BLUETOOTH_EVERY: Duration = Duration::from_secs(2);
/// How often a session action looks at its clock: it fades the screen to black over 300 ms and waits 50 ms.
const SESSION_STEP_MS: u32 = 50;
/// The black overlay of a session action fades in over 300 ms, waits 50 ms and asks (`SessionPower.qml:93-125`).
const FADE_OUT: Duration = Duration::from_millis(300);
const FADE_PAUSE: Duration = Duration::from_millis(50);
/// How long the overlay waits for the session to end before it gives up, and after a suspend.
const RECOVER: Duration = Duration::from_secs(10);
const RECOVER_AFTER_SUSPEND: Duration = Duration::from_millis(1500);

/// The scale the card opens from, about the middle of its top edge (`Theme.popupInitialScale`).
pub const OPEN_SCALE: f64 = 0.9;

/// How the card appears and goes: it fades in over 160 ms and out over 120 ms along out cubic (`Theme.popupOpenMotion`,
/// `Theme.popupCloseMotion`), and on opening it grows from [`OPEN_SCALE`] about the middle of its top edge (the host sets the card's
/// pivot to that point and scales the card with one track: `PopupSpec::zoom_from`).
pub fn card_motion() -> PopupMotion {
    PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.12, Curve::OutCubic)),
    }
}

/// A host-drawn card around `content`: the translucent fill 1 px inside the edge, clipped to the corners.
fn card(content: impl IntoElement) -> Element {
    let tokens = use_tokens();
    rect()
        .expanded()
        .padding(1.0)
        .child(
            rect()
                .expanded()
                .tw(&tokens, &[clip(), bg(Paint::Desk(DeskPaint::Popup))])
                .child(content),
        )
        .into_element()
}

/// The card's root as the popup draws it.
#[derive(Clone, PartialEq)]
pub struct Card {
    pub ctx: Ctx,
}

impl Component for Card {
    fn render(&self) -> impl IntoElement {
        card(Root {
            ctx: self.ctx.clone(),
        })
    }
}

struct Open {
    id: PopupId,
    output: Rect,
    anchor: Option<Rect>,
    height: f64,
    rect: Rect,
}

struct Run {
    action: SessionAction,
    started: Instant,
    asked: bool,
    deadline: Option<Instant>,
}

/// What the plugin owns.
pub struct Plugin {
    host: Option<Host>,
    hub: Hub,
    model: Model,
    tx: Tx,
    services: RefCell<Services>,
    handle: RefCell<Option<Handle>>,
    flat: Cell<bool>,
    open: RefCell<Option<Open>>,
    measured: Rc<Cell<f32>>,
    me: RefCell<Weak<Plugin>>,
    state_dir: std::path::PathBuf,
    prefs_configured: Cell<bool>,
    awake: RefCell<Option<Child>>,
    scan: RefCell<Option<Arc<Stop>>>,
    /// The black overlay of each output: the node a motion is played on and the node that sits in the band.
    fades: RefCell<Vec<(Nid, Nid)>>,
    /// What asks the compositor's session for a verb: the compositor's, unless a test puts another.
    session_call: RefCell<SessionCall>,
    run: RefCell<Option<Run>>,
    last: RefCell<Timers>,
    /// What reads BlueZ: the system's, unless a test puts another.
    bluetooth: RefCell<work::BluetoothRead>,
    /// The timer that reads the open card's services again: alive while the card is open.
    poll: RefCell<Option<Subscription>>,
    /// What the sources keep subscribed to the compositor's services.
    sources: RefCell<Option<Sources>>,
    ctx: RefCell<Option<Ctx>>,
    /// What the dock keeps clear under the card (`dockSafeInset`, `shell.qml:565`), from the dock's edge.
    dock: Cell<f64>,
    /// The session manager's part: whether it hosts the session, the requests asked of it and the monitor that follows them.
    hosting: RefCell<hosted::Hosting>,
    /// The look at `bingux.toml` and the state file that makes the card follow a change made while it runs.
    prefs_watch: RefCell<Option<bingux_config::Watch>>,
}

#[derive(Default)]
struct Timers {
    controls: Option<Instant>,
    network: Option<Instant>,
    media: Option<Instant>,
    bluetooth: Option<Instant>,
}

fn due(slot: &mut Option<Instant>, every: Duration, now: Instant) -> bool {
    if slot.is_none_or(|last| now.duration_since(last) >= every) {
        *slot = Some(now);
        true
    } else {
        false
    }
}

impl Plugin {
    pub fn new(host: Option<Host>, hub: Hub, state_dir: std::path::PathBuf) -> Rc<Self> {
        let measured = Rc::new(Cell::new(0.0_f32));
        let tx = Tx::new(host.as_ref().map(Host::poster));
        let session_call = host_session_call(host.clone());
        let plugin = Rc::new(Self {
            host,
            model: hub.model,
            hub,
            tx,
            services: RefCell::default(),
            handle: RefCell::default(),
            flat: Cell::new(false),
            dock: Cell::new(Edge::absent().popup_inset()),
            open: RefCell::default(),
            measured: Rc::clone(&measured),
            me: RefCell::default(),
            state_dir,
            prefs_configured: Cell::new(false),
            awake: RefCell::default(),
            scan: RefCell::default(),
            fades: RefCell::default(),
            session_call: RefCell::new(session_call),
            run: RefCell::default(),
            last: RefCell::default(),
            bluetooth: RefCell::new(work::system_bluetooth()),
            poll: RefCell::default(),
            sources: RefCell::default(),
            ctx: RefCell::default(),
            hosting: RefCell::new(hosted::Hosting::from_env()),
            prefs_watch: RefCell::default(),
        });
        plugin.show_manager();
        *plugin.me.borrow_mut() = Rc::downgrade(&plugin);
        let actions: Rc<dyn Actions> = plugin.clone();
        *plugin.ctx.borrow_mut() = Some(Ctx {
            model: plugin.model,
            actions,
            height: measured,
        });
        plugin
    }

    pub fn set_services(&self, started: Sources) {
        *self.services.borrow_mut() = started.services.clone();
        *self.sources.borrow_mut() = Some(started);
    }

    /// Reads the preferences into the model.
    pub fn read_prefs(&self) {
        let loaded = prefs::load(&self.state_dir);
        self.prefs_configured.set(loaded.configured);
        self.hub.data(|data| {
            data.shown = loaded.shown;
            data.order = loaded.order;
            data.groups = loaded.groups;
            data.awake_available = work::awake_available();
        });
    }

    /// Reads the preferences again when `bingux.toml` or the state file changed (`BinguxPreferences.qml:259-266`): a thread of the
    /// `bingux-config` watch looks at the files, reads them when they changed and queues what it made; the plugin thread only
    /// applies the newest in the turn the wake asks for.
    fn follow_prefs<S: bingux_shell_host::Stage>(
        self: &Rc<Self>,
        shell: &mut bingux_shell_host::Shell<S>,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel::<prefs::Loaded>();
        let late = bingux_shell_host::LateWaker::new();
        shell.bind(&late);
        let paths = vec![
            bingux_config::config_path(),
            self.state_dir.join("controls.json"),
        ];
        let state_dir = self.state_dir.clone();
        match bingux_config::watch(paths, Duration::from_millis(500), move || {
            let _ = sender.send(prefs::load(&state_dir));
            late.wake();
        }) {
            Ok(watch) => *self.prefs_watch.borrow_mut() = Some(watch),
            Err(error) => {
                if let Some(host) = &self.host {
                    host.say(
                        LogLevel::Warn,
                        &format!(
                            "control-centre: changes of bingux.toml are not followed: {error}"
                        ),
                    );
                }
            }
        }
        let me = Rc::downgrade(self);
        shell.on_wake(move || {
            if let Some(loaded) = receiver.try_iter().last()
                && let Some(plugin) = me.upgrade()
            {
                plugin.apply_prefs(loaded);
            }
        });
    }

    /// Puts preferences the watch read into the model: what is read from the system stays, and a reading equal to what the model
    /// holds changes nothing (the model repaints only on a difference), so the importer rewriting the file does not touch a card
    /// that is mid-motion.
    pub fn apply_prefs(&self, loaded: prefs::Loaded) {
        self.prefs_configured.set(loaded.configured);
        self.hub.data(|data| {
            data.shown = loaded.shown;
            data.order = loaded.order;
            data.groups = loaded.groups;
        });
    }

    pub fn install<S: bingux_shell_host::Stage>(
        self: &Rc<Self>,
        shell: &mut bingux_shell_host::Shell<S>,
    ) {
        *self.handle.borrow_mut() = Some(shell.handle());
        self.follow_prefs(shell);
        let caps = Caps::read(shell.stage());
        self.flat.set(!caps.program);
        self.hub.attach(shell.waker());
        // The black overlay of a session action: one per output, clear until it is asked to fade in.
        let mut spec = SurfaceSpec::new(
            "bingux-session-fade",
            Band::Overlay,
            bingux_shell_host::Anchor {
                top: true,
                right: true,
                bottom: true,
                left: true,
            },
            Size::default(),
        );
        spec.input = false;
        let plugin = Rc::clone(self);
        shell.add_surface(
            spec,
            Box::new(move |attach: &Attach| -> Box<dyn Content> {
                plugin.fades.borrow_mut().push((attach.node, attach.stack));
                attach.handle.set_number(attach.node, "opacity", 0.0);
                Box::new(Placeholder::new(
                    Rgba::new(0, 0, 0, 255),
                    Vec::new(),
                    "Session fade",
                    |_| {},
                    |_| {},
                ))
            }),
        );
    }

    fn handle(&self) -> Option<Handle> {
        self.handle.borrow().clone()
    }

    fn ctx(&self) -> Ctx {
        self.ctx
            .borrow()
            .clone()
            .expect("the context is made with the plugin")
    }

    /// Whether the card is up.
    pub fn is_open(&self) -> bool {
        self.open.borrow().is_some()
    }

    fn emit(&self, announce: fn(&Host, &str)) {
        let Some(host) = &self.host else { return };
        announce(host, events::PANEL);
    }

    /// The output whose rectangle holds the point, else the primary one.
    fn output_at(&self, name: &str, anchor: Option<Rect>) -> Option<Rect> {
        let outputs = self.host.as_ref()?.outputs().ok()?;
        let rect_of = |output: &gnoblin::tree::Screen| {
            Rect::new(
                output.get_f64("x").unwrap_or(0.0),
                output.get_f64("y").unwrap_or(0.0),
                output.get_f64("width").unwrap_or(0.0),
                output.get_f64("height").unwrap_or(0.0),
            )
        };
        if !name.is_empty()
            && let Some(output) = outputs
                .iter()
                .find(|output| output.get_text("name").as_deref().ok() == Some(name))
        {
            return Some(rect_of(output));
        }
        if let Some(anchor) = anchor
            && let Some(found) = outputs.iter().map(rect_of).find(|rect| {
                rect.contains(
                    anchor.x + anchor.width / 2.0,
                    anchor.y + anchor.height / 2.0,
                )
            })
        {
            return Some(found);
        }
        let output = outputs
            .iter()
            .find(|output| output.get_bool("primary").unwrap_or(false))
            .or_else(|| outputs.first())?;
        Some(rect_of(output))
    }

    /// Opens the card under `anchor`.
    pub fn open(self: &Rc<Self>, anchor: Option<Rect>, output_name: &str) {
        if self.is_open() {
            return;
        }
        if let Some(output) = self.output_at(output_name, anchor) {
            self.open_on(output, anchor);
        }
    }

    /// Opens the card on the output whose rectangle is `output`.
    pub fn open_on(self: &Rc<Self>, output: Rect, anchor: Option<Rect>) {
        if self.is_open() {
            return;
        }
        let Some(handle) = self.handle() else {
            return;
        };
        self.hub.view(|view| *view = Default::default());
        let estimate = 553.0;
        let rect = placement::card(output, anchor, estimate, self.dock.get());
        let ctx = self.ctx();
        let measured = Rc::clone(&self.measured);
        measured.set(0.0);
        let flat = self.flat.get();
        let caps = handle.caps();
        let me = self.me.borrow().clone();
        let build_me = me.clone();
        let id = handle.open_popup_with(move || {
            let plugin = build_me.upgrade()?;
            let root_ctx = ctx.clone();
            let mut inner = EmbedContent::new(
                move || {
                    // A renderer that cannot blur draws the flat palette (`Theme.softwareRendering`): opaque surfaces.
                    let card = Card {
                        ctx: root_ctx.clone(),
                    };
                    if flat {
                        flat_desktop_scope(card).into_element()
                    } else {
                        desktop_scope(card).into_element()
                    }
                },
                (rect.width as f32, rect.height as f32),
                1.0,
                Appearance::default(),
            );
            // `Theme.reducedMotion` is on for the preference and for the software renderer: the card then appears and goes at
            // once. The root keeps the scheme and accent it follows; only its motion changes.
            if flat {
                inner.set_reduced_motion(true);
            }
            let animated = inner
                .appearance()
                .is_some_and(|appearance| !appearance.reduced_motion);
            // The card's corners and outlines are a function of the appearance: the content keeps its node in them.
            inner.follow_look(menu_look);
            let mut spec = PopupSpec::new("bingux-controls", rect, (rect.width, rect.height));
            spec.rect = Some(rect);
            spec.look = inner.look(&caps);
            if animated {
                spec.motion = Some(card_motion());
                spec.zoom_from = Some(OPEN_SCALE);
            }
            spec.keyboard = true;
            spec.close_on_escape = false;
            let dismissed = me.clone();
            spec.hooks = Hooks {
                on_open: None,
                on_dismiss: Some(Rc::new(move || {
                    if let Some(plugin) = dismissed.upgrade() {
                        plugin.gone();
                    }
                })),
                ..Hooks::default()
            };
            let keys = Rc::downgrade(&plugin);
            let sizes = Rc::downgrade(&plugin);
            Some((
                spec,
                Box::new(Keyed {
                    inner,
                    measured: Rc::clone(&measured),
                    reported: 0.0,
                    on_key: Box::new(move |key| {
                        let plan = keys.upgrade().map(|plugin| plugin.key_plan(key));
                        let keys = keys.clone();
                        Box::new(move || {
                            if let (Some(plugin), Some(plan)) = (keys.upgrade(), plan) {
                                plugin.follow(plan);
                            }
                        })
                    }),
                    on_height: Box::new(move |height| {
                        if let Some(plugin) = sizes.upgrade() {
                            plugin.resize(f64::from(height));
                        }
                    }),
                }) as Box<dyn Content>,
            ))
        });
        *self.open.borrow_mut() = Some(Open {
            id,
            output,
            anchor,
            height: estimate,
            rect,
        });
        self.entered();
        self.emit(panels::opened);
    }

    /// The card is up: the services behind it are read at once, and again on a timer while it stays up.
    fn entered(self: &Rc<Self>) {
        let tx = self.tx.clone();
        work::read_controls(&tx);
        work::read_link(&tx);
        work::read_account(&tx);
        let mut last = self.last.borrow_mut();
        last.controls = Some(Instant::now());
        last.media = Some(Instant::now());
        last.bluetooth = Some(Instant::now());
        last.network = None;
        drop(last);
        self.read_bluetooth(true);
        self.read_media();
        if let Some(host) = &self.host {
            let me = Rc::downgrade(self);
            match host.every(POLL_MS, move |_| {
                if let Some(plugin) = me.upgrade() {
                    plugin.poll();
                }
            }) {
                Ok(timer) => *self.poll.borrow_mut() = Some(timer),
                Err(error) => host.say(
                    LogLevel::Warn,
                    &format!("control-centre: the card's timer could not be started: {error}"),
                ),
            }
        }
    }

    fn read_media(&self) {
        if let Some(media) = self.services.borrow().media.clone() {
            sources::read_media(&media, &self.hub);
        }
    }

    /// The dock's edge changed: the card keeps clear of what it says, also while it is open (`popupDockSafeBottom` is a binding).
    pub fn follow_dock(&self, edge: &Edge) {
        let inset = edge.popup_inset();
        if self.dock.replace(inset) == inset {
            return;
        }
        let height = self.open.borrow().as_ref().map(|open| open.height);
        if let Some(height) = height {
            self.resize(height);
        }
    }

    /// The card's content turned out `content` tall: the popup follows.
    fn resize(&self, content: f64) {
        let mut open = self.open.borrow_mut();
        let Some(open) = open.as_mut() else { return };
        // The content is the card without the 1 px of fill-edge on each side.
        let rect = placement::card(
            open.output,
            open.anchor,
            (content + 2.0).ceil(),
            self.dock.get(),
        );
        if (rect.height - open.rect.height).abs() < 0.5 && (rect.y - open.rect.y).abs() < 0.5 {
            return;
        }
        open.height = content;
        let moved = (rect.x != open.rect.x, rect.y != open.rect.y);
        open.rect = rect;
        if let Some(handle) = self.handle() {
            // A card that reaches the dock's clearance moves up as it grows: its place goes out with its size, which the host
            // writes together with the picture drawn for it.
            handle.resize_popup(open.id, (rect.width, rect.height));
            if moved.0 {
                handle.set_popup_number(open.id, "x", rect.x);
            }
            if moved.1 {
                handle.set_popup_number(open.id, "y", rect.y);
            }
        }
    }

    /// What a key does, decided from the state the card was in when the key came: the search field clears itself on Escape, and
    /// the key must then not also take the page back (`TailscalePage.qml:67-73`).
    pub fn key_plan(&self, key: &str) -> KeyPlan {
        let view = self.model.view.peek();
        let tailscale = view.tailscale.as_ref();
        match key {
            "Escape" => match tailscale {
                Some(state) if state.pending.is_some() => KeyPlan::ClearChoice,
                Some(state) if !state.query.is_empty() => KeyPlan::ClearSearch,
                Some(_) => KeyPlan::Back,
                None if view.page.is_some() => KeyPlan::Back,
                None => KeyPlan::Close,
            },
            "Left" => match tailscale {
                Some(state) if !state.query.is_empty() => KeyPlan::Nothing,
                Some(_) => KeyPlan::Back,
                None if view.page.is_some() => KeyPlan::Back,
                None => KeyPlan::Nothing,
            },
            "Down" | "Up" | "Home" | "End"
                if tailscale.is_some_and(|state| state.tab != crate::tailscale::Tab::Settings) =>
            {
                KeyPlan::Row(match key {
                    "Down" => RowMove::Next,
                    "Up" => RowMove::Previous,
                    "Home" => RowMove::First,
                    _ => RowMove::Last,
                })
            }
            "Return" | "Enter" if tailscale.is_some_and(|state| state.navigating) => {
                KeyPlan::Choose
            }
            _ => KeyPlan::Nothing,
        }
    }

    /// A key the card heard, decided and done at once.
    pub fn key(&self, key: &str) {
        self.follow(self.key_plan(key));
    }

    /// Does what [`key_plan`](Self::key_plan) decided.
    pub fn follow(&self, plan: KeyPlan) {
        match plan {
            KeyPlan::Nothing => {}
            KeyPlan::Close => self.close(),
            KeyPlan::Back => {
                let ts_open = self.model.view.peek().tailscale.is_some();
                if ts_open {
                    self.tailscale_open(false);
                } else {
                    self.page(None, false);
                }
            }
            KeyPlan::ClearChoice => self.tailscale_edit(&|state| state.pending = None),
            KeyPlan::ClearSearch => self.tailscale_edit(&|state| {
                state.query.clear();
                state.current = 0;
            }),
            KeyPlan::Row(movement) => {
                let count = self.table_rows();
                self.tailscale_edit(&|state| {
                    let last = count.saturating_sub(1);
                    state.current = match movement {
                        RowMove::Next if state.navigating => (state.current + 1).min(last),
                        RowMove::Next | RowMove::First => 0,
                        RowMove::Previous => state.current.saturating_sub(1),
                        RowMove::Last => last,
                    };
                    state.navigating = count > 0;
                });
            }
            KeyPlan::Choose => {
                let node = {
                    let data = self.model.data.peek();
                    let view = self.model.view.peek();
                    match (crate::tailscale::row(&data.vpns), view.tailscale.as_ref()) {
                        (Some(vpn), Some(state)) => crate::tailscale::filtered(vpn, state)
                            .get(state.current)
                            .map(|node| (*node).clone())
                            .map(|node| (vpn.exit_node == node.id, node)),
                        _ => None,
                    }
                };
                if let Some((active, node)) = node {
                    let editable = {
                        let data = self.model.data.peek();
                        data.ready
                            && !data.busy
                            && crate::tailscale::row(&data.vpns).is_some_and(|vpn| vpn.can_toggle)
                    };
                    self.tailscale_edit(&|state| {
                        if state.tab == crate::tailscale::Tab::Exit
                            && !active
                            && editable
                            && node.online
                        {
                            state.pending = Some(crate::tailscale::Pending {
                                id: node.id.clone(),
                                label: crate::tailscale::exit_label(&node),
                            });
                        }
                    });
                }
            }
        }
    }

    /// How many rows the Tailscale table has now.
    fn table_rows(&self) -> usize {
        let data = self.model.data.peek();
        let view = self.model.view.peek();
        match (crate::tailscale::row(&data.vpns), view.tailscale.as_ref()) {
            (Some(vpn), Some(state)) => crate::tailscale::filtered(vpn, state).len(),
            _ => 0,
        }
    }

    /// The host closed the card (an outside click): the plugin only follows.
    fn gone(&self) {
        if self.open.borrow_mut().take().is_some() {
            self.left();
        }
    }

    fn left(&self) {
        if let Some(timer) = self.poll.borrow_mut().take() {
            let _ = timer.unsubscribe();
        }
        self.stop_scan();
        self.hub.view(|view| {
            let session = std::mem::take(&mut view.session);
            *view = Default::default();
            if session.busy {
                view.session = session;
            }
        });
        self.emit(panels::closed);
    }

    /// Opens, closes or toggles the card.
    pub fn request(self: &Rc<Self>, action: Action, anchor: Option<Rect>, output: &str) {
        match (action, self.is_open()) {
            (Action::Close, _) | (Action::Toggle, true) => self.close(),
            (_, true) => {}
            _ => self.open(anchor, output),
        }
        // The request came from an event, not from the shell's own input, so no turn is due: ask for one, or the popup the
        // request opened or closed would wait for the next compositor event.
        self.hub.wake();
    }

    /// Opens the card on a page (`controls page <name>`).
    pub fn open_page(self: &Rc<Self>, page: Page, input: bool) {
        if !self.is_open() {
            self.open(None, "");
        }
        Actions::page(self.as_ref(), Some(page), input);
        self.hub.wake();
    }

    /// Another panel opened.
    pub fn other_opened(&self) {
        self.close();
        self.hub.wake();
    }

    fn stop_scan(&self) {
        if let Some(stop) = self.scan.borrow_mut().take() {
            stop.set();
        }
        self.hub.data(|data| data.bluetooth.discovering = false);
    }

    fn start_scan(&self) {
        if self.scan.borrow().is_some() {
            return;
        }
        let data = self.model.data.peek().clone();
        if !data.bluetooth.adapter || !data.bluetooth.powered {
            return;
        }
        // The scan holds the adapter while its worker lives: it reads the devices every two seconds until it is stopped.
        let stop = self.tx.start("bingux-cc-scan", |stop, tx| {
            let Ok(bluez) = bingux_system::bluetooth::Bluetooth::system() else {
                return;
            };
            let Ok(_scan) = bluez.scan() else { return };
            while !stop.sleep(Duration::from_secs(2)) {
                work::read_bluetooth(tx, work::system_bluetooth(), false);
            }
        });
        if stop.is_some() {
            *self.scan.borrow_mut() = stop;
            self.hub.data(|data| data.bluetooth.discovering = true);
        }
    }

    /// Runs what the workers posted, on the plugin's thread.
    pub fn deliver(&self) {
        for post in self.tx.take() {
            post(self);
        }
    }

    /// A worker's answer: the data it found is written into the model here.
    pub fn apply(&self, change: Change) {
        let mut data = self.model.data.peek().clone();
        let before = data.clone();
        change(&mut data);
        // The scan keeps `discovering` true while it holds the adapter.
        if self.scan.borrow().is_some() {
            data.bluetooth.discovering = true;
        }
        if data != before {
            let mut state = self.model.data;
            state.set(data);
            self.hub.wake();
        }
    }

    /// Reads the network link again: the tile shows it whether the card is open or not.
    pub fn poll_link(&self) {
        work::read_link(&self.tx);
    }

    /// One look at the open card's timers: the optional tiles, the network page and the media position are read again when due.
    pub fn poll(&self) {
        self.poll_at(Instant::now());
    }

    /// [`poll`](Self::poll) at the time `now`.
    pub fn poll_at(&self, now: Instant) {
        if !self.is_open() {
            return;
        }
        let page = self.model.view.peek().page;
        let (controls, network, media, bluetooth) = {
            let mut last = self.last.borrow_mut();
            (
                due(&mut last.controls, CONTROLS_EVERY, now),
                page == Some(Page::Network) && due(&mut last.network, NETWORK_EVERY, now),
                due(&mut last.media, MEDIA_EVERY, now),
                due(&mut last.bluetooth, BLUETOOTH_EVERY, now),
            )
        };
        if controls {
            work::read_controls(&self.tx);
        }
        if network {
            work::read_network(&self.tx);
        }
        if media {
            self.read_media();
        }
        if bluetooth {
            self.read_bluetooth(true);
        }
    }

    /// Reads BlueZ for the tile and the page.
    fn read_bluetooth(&self, keep_busy: bool) {
        work::read_bluetooth(&self.tx, self.bluetooth.borrow().clone(), keep_busy);
    }

    /// Puts `read` in place of the system's BlueZ. For tests.
    pub fn use_bluetooth(&self, read: work::BluetoothRead) {
        *self.bluetooth.borrow_mut() = read;
    }

    fn fade_to(&self, opacity: f64, seconds: f64, curve: Curve) {
        let Some(handle) = self.handle() else { return };
        for (node, _) in self.fades.borrow().iter() {
            handle.animate(
                *node,
                Motion {
                    property: "opacity",
                    to: opacity,
                    seconds,
                    delay: 0.0,
                    curve,
                },
            );
        }
    }

    /// A session request was answered: a refused one brings the screen back, an accepted one waits for the session to end.
    fn session_done(&self, ok: bool) {
        let now = Instant::now();
        let mut run = self.run.borrow_mut();
        let Some(current) = run.as_mut() else { return };
        if ok {
            current.deadline = Some(
                now + if current.action == SessionAction::Suspend {
                    RECOVER_AFTER_SUSPEND
                } else {
                    RECOVER
                },
            );
        } else {
            *run = None;
            drop(run);
            self.fade_to(0.0, 0.18, Curve::OutCubic);
            self.hub.view(|view| {
                view.session.busy = false;
                view.session.error = "Could not complete this request. Try again.".to_owned();
            });
        }
    }

    /// Looks at the clock of a session action: asks for the request once the screen is black, and gives the screen back when the
    /// session has not ended by the deadline.
    pub fn advance_session(self: &Rc<Self>, now: Instant) {
        let ask = {
            let mut run = self.run.borrow_mut();
            let Some(current) = run.as_mut() else { return };
            if !current.asked && now.duration_since(current.started) >= FADE_OUT + FADE_PAUSE {
                current.asked = true;
                current.deadline = Some(now + RECOVER);
                Some(current.action)
            } else {
                None
            }
        };
        // The run is not borrowed while the request goes out: a call that is answered at once would reach `session_done`.
        if let Some(action) = ask
            && !self.ask_session(action)
        {
            *self.run.borrow_mut() = None;
            self.fade_to(0.0, 0.18, Curve::OutCubic);
            self.hub.view(|view| {
                view.session.busy = false;
                view.session.error = "Could not complete this request. Try again.".to_owned();
            });
            return;
        }
        let mut run = self.run.borrow_mut();
        let Some(current) = run.as_mut() else { return };
        if current.deadline.is_some_and(|deadline| now >= deadline) {
            *run = None;
            drop(run);
            self.fade_to(0.0, 0.18, Curve::OutCubic);
            self.hub.view(|view| {
                view.session.busy = false;
                view.session.pending = None;
            });
        }
    }

    /// Asks the compositor's session to do `action` (`gnoblin.session`'s `logout`, `reboot`, `poweroff` or `suspend`). The answer
    /// reaches [`Self::session_done`] on the plugin thread. False when the request could not go out.
    fn ask_session(self: &Rc<Self>, action: SessionAction) -> bool {
        let Some(method) = action.method() else {
            return false;
        };
        let me = Rc::downgrade(self);
        let call = self.session_call.borrow().clone();
        call(
            method,
            Box::new(move |ok| {
                if let Some(plugin) = me.upgrade() {
                    plugin.session_done(ok);
                }
            }),
        )
    }

    /// Puts `call` in place of the compositor's session verbs. For tests.
    pub fn use_session_call(&self, call: SessionCall) {
        *self.session_call.borrow_mut() = call;
    }

    /// Looks at a session action's clock again soon, for as long as there is one.
    fn watch_session(self: &Rc<Self>) {
        let Some(host) = &self.host else { return };
        let me = Rc::downgrade(self);
        let _ = host.after(SESSION_STEP_MS, move |_| {
            let Some(plugin) = me.upgrade() else { return };
            plugin.advance_session(Instant::now());
            if plugin.run.borrow().is_some() {
                plugin.watch_session();
            }
        });
    }

    fn change_data(&self, change: impl FnOnce(&mut crate::model::Data)) {
        self.hub.data(change);
    }

    fn start_program(&self, program: &str, arguments: &[&str]) {
        let Some(host) = &self.host else { return };
        let result = host
            .command(program)
            .args(arguments.iter().map(|argument| (*argument).to_owned()))
            .stdout(gnoblin::process::Stream::Discard)
            .stderr(gnoblin::process::Stream::Discard)
            .spawn();
        if let Err(error) = result {
            host.say(
                LogLevel::Warn,
                &format!("control-centre: {program} could not be started: {error}"),
            );
        }
    }

    /// Writes to the default device of one direction. A card with no device to write to, and a write the service refuses, leave a
    /// line in the log: the card shows the asked level at once, so nothing on the screen says the sound did not follow.
    fn write_device(
        &self,
        input: bool,
        what: &str,
        write: impl FnOnce(&AudioDevice) -> gnoblin::Result<()>,
    ) {
        let direction = if input { "input" } else { "output" };
        let Some(device) = self.services.borrow().default_device(input) else {
            self.warn(&format!(
                "control-centre: the {what} was not written: there is no default {direction} device"
            ));
            return;
        };
        if let Err(error) = write(&device) {
            self.warn(&format!(
                "control-centre: the {direction} {what} was not written: {error}"
            ));
        }
    }

    /// A line of the compositor's log at warning level.
    fn warn(&self, line: &str) {
        if let Some(host) = &self.host {
            host.say(LogLevel::Warn, line);
        }
    }
}

impl Actions for Plugin {
    fn page(&self, page: Option<Page>, input: bool) {
        let left_bluetooth =
            self.model.view.peek().page == Some(Page::Bluetooth) && page != Some(Page::Bluetooth);
        if left_bluetooth {
            self.stop_scan();
        }
        self.hub.view(|view| {
            view.page = page;
            view.input = input;
            if page.is_none() {
                view.details_open = false;
            }
            view.tailscale = None;
            if page != Some(Page::Session) && !view.session.busy {
                view.session = Default::default();
            }
        });
        let tx = self.tx.clone();
        match page {
            Some(Page::Network) => {
                self.change_data(|data| {
                    data.net.error.clear();
                    data.net.loading_connections = true;
                    data.net.scanning = true;
                });
                self.last.borrow_mut().network = Some(Instant::now());
                work::read_network(&tx);
            }
            Some(Page::Bluetooth) => {
                self.read_bluetooth(false);
                if let Some(me) = self.me.borrow().upgrade() {
                    // The scan starts once the adapter state is known.
                    let weak = Rc::downgrade(&me);
                    if let Some(host) = &self.host {
                        let _ = host.after(400, move |_| {
                            if let Some(plugin) = weak.upgrade() {
                                plugin.start_scan();
                            }
                        });
                    }
                }
            }
            Some(Page::Vpn) | Some(Page::Power) | Some(Page::Customise) => work::read_controls(&tx),
            _ => {}
        }
    }

    fn settings(&self, panel: &str) {
        let program = bingux_shell_host::install::program("BINGUX_SETTINGS_BIN", "bingux-settings");
        if panel.is_empty() {
            self.start_program(&program, &[]);
        } else {
            self.start_program(&program, &[panel]);
        }
        self.close();
    }

    fn lock(&self) {
        // The session manager locks and animates; a refusal is shown as a notice. Without it the lock screen is started.
        if self.hosting.borrow().hosted {
            self.request_hosted(crate::bsm::Request::Lock, true);
        } else {
            let program = bingux_shell_host::install::program("BINGUX_LOCK_BIN", "bingux-lock");
            self.start_program(&program, &[]);
        }
        self.close();
    }

    fn volume(&self, input: bool, value: f64) {
        let maximum = if input { 1.0 } else { 1.5 };
        let value = value.clamp(0.0, maximum);
        self.write_device(input, "volume", |device| device.set_volume(value));
        self.write_device(input, "mute", |device| device.set_muted(false));
        self.change_data(|data| {
            let level = if input {
                &mut data.input
            } else {
                &mut data.output
            };
            level.volume = value;
            level.muted = false;
        });
    }

    fn mute(&self, input: bool) {
        let muted = {
            let data = self.model.data.peek();
            if input {
                data.input.muted
            } else {
                data.output.muted
            }
        };
        self.write_device(input, "mute", |device| device.set_muted(!muted));
        self.change_data(|data| {
            let level = if input {
                &mut data.input
            } else {
                &mut data.output
            };
            level.muted = !muted;
        });
    }

    fn select_device(&self, _input: bool, id: u64) {
        let services = self.services.borrow();
        if let (Some(audio), Some(device)) = (services.audio.as_ref(), services.device(id)) {
            let _ = audio.set_default(&device);
        }
    }

    fn wifi_power(&self, on: bool) {
        self.change_data(|data| {
            data.net.radio_busy = true;
            data.net.error.clear();
        });
        work::set_wifi(&self.tx.clone(), on);
    }

    fn connection(&self, uuid: &str, up: bool) {
        let data = self.model.data.peek().clone();
        if data.net.pending.is_some() {
            return;
        }
        let Some(connection) = data
            .net
            .connections
            .iter()
            .find(|connection| connection.uuid == uuid)
        else {
            self.change_data(|data| {
                data.net.error = "Saved connection not found; refresh the network list".to_owned();
            });
            return;
        };
        if up
            && connection.kind == "802-11-wireless"
            && data.net.radio == crate::model::Radio::Disabled
        {
            self.change_data(|data| {
                data.net.error = "Wi-Fi is off. Turn it on before connecting.".to_owned();
            });
            return;
        }
        if connection.connected == up {
            return;
        }
        let uuid = uuid.to_owned();
        self.change_data(|data| {
            data.net.error.clear();
            data.net.pending = Some((uuid.clone(), up));
        });
        work::change_connection(&self.tx.clone(), uuid, up);
    }

    fn bluetooth_power(&self, on: bool) {
        self.change_data(|data| {
            if data.bluetooth.adapter {
                data.bluetooth.powered = on;
            }
        });
        if !on {
            self.stop_scan();
        }
        work::bluetooth_write(&self.tx.clone(), move |bluez| bluez.set_powered(on));
        if on
            && self.model.view.peek().page == Some(Page::Bluetooth)
            && let Some(me) = self.me.borrow().upgrade()
        {
            let weak = Rc::downgrade(&me);
            if let Some(host) = &self.host {
                let _ = host.after(600, move |_| {
                    if let Some(plugin) = weak.upgrade() {
                        plugin.start_scan();
                    }
                });
            }
        }
    }

    fn bluetooth_device(&self, mac: &str, connect: bool) {
        let owned = mac.to_owned();
        self.change_data(|data| {
            if let Some(device) = data
                .bluetooth
                .devices
                .iter_mut()
                .find(|device| device.mac == owned)
            {
                device.busy = Some(connect);
            }
        });
        let mac = mac.to_owned();
        work::bluetooth_write(&self.tx.clone(), move |bluez| {
            if connect {
                bluez.connect(&mac)
            } else {
                bluez.disconnect(&mac)
            }
        });
    }

    fn bluetooth_search(&self) {
        if self.scan.borrow().is_some() {
            self.stop_scan();
        } else {
            self.start_scan();
        }
    }

    fn dnd(&self, on: bool) {
        self.change_data(|data| {
            data.busy = true;
            data.dnd = on;
        });
        work::set_dnd(&self.tx.clone(), on);
    }

    fn night_light(&self, on: bool) {
        self.change_data(|data| {
            data.busy = true;
            data.night.enabled = on;
        });
        work::set_night_light(&self.tx.clone(), on);
    }

    fn power_profile(&self, name: &str) {
        self.change_data(|data| data.busy = true);
        work::set_profile(&self.tx.clone(), name.to_owned());
    }

    fn awake(&self) {
        let on = self.awake.borrow().is_some();
        if on {
            if let Some(mut child) = self.awake.borrow_mut().take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            self.change_data(|data| data.awake = false);
            return;
        }
        let Some(mut command) = work::inhibit_command() else {
            return;
        };
        match command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                *self.awake.borrow_mut() = Some(child);
                self.change_data(|data| {
                    data.awake = true;
                    data.error.clear();
                });
            }
            Err(_) => self.change_data(|data| {
                data.awake = false;
                data.error = "Keep Awake could not be started.".to_owned();
            }),
        }
    }

    fn vpn(&self, id: &str, on: bool) {
        self.change_data(|data| data.busy = true);
        work::set_vpn(&self.tx.clone(), id.to_owned(), on);
    }

    fn show_control(&self, name: &str, on: bool) {
        let mut shown = self.model.data.peek().shown;
        match name {
            "vpn" => shown.vpn = on,
            "dnd" => shown.dnd = on,
            "nightLight" => shown.night_light = on,
            "power" => shown.power = on,
            "awake" => shown.awake = on,
            _ => return,
        }
        let saved = prefs::save(&self.state_dir, self.prefs_configured.get(), shown);
        self.change_data(|data| {
            data.shown = shown;
            data.error = saved.err().unwrap_or_default();
        });
    }

    fn public_details(&self, open: bool) {
        self.hub.view(|view| view.details_open = open);
        if open
            && !matches!(
                self.model.data.peek().public,
                crate::model::Public::Ready { .. }
            )
        {
            self.change_data(|data| data.public = crate::model::Public::Busy);
            work::read_public(&self.tx.clone());
        }
    }

    fn tailscale_open(&self, open: bool) {
        self.hub.view(|view| {
            view.tailscale = open.then(crate::tailscale::State::default);
        });
        if open {
            work::read_controls(&self.tx.clone());
        }
    }

    fn tailscale_edit(&self, edit: &dyn Fn(&mut crate::tailscale::State)) {
        self.hub.view(|view| {
            if let Some(state) = &mut view.tailscale {
                edit(state);
            }
        });
    }

    fn tailscale_apply(&self) {
        let Some(pending) = self
            .model
            .view
            .peek()
            .tailscale
            .as_ref()
            .and_then(|state| state.pending.clone())
        else {
            return;
        };
        self.change_data(|data| data.busy = true);
        self.tailscale_edit(&|state| state.pending = None);
        work::set_tailscale_exit(&self.tx.clone(), pending.id);
    }

    fn tailscale_flag(&self, flag: &str, on: bool) {
        self.change_data(|data| data.busy = true);
        work::set_tailscale_flag(&self.tx.clone(), flag.to_owned(), on);
    }

    fn tailscale_copy(&self, id: &str) {
        let data = self.model.data.peek();
        let address = crate::tailscale::row(&data.vpns)
            .and_then(|vpn| vpn.nodes.iter().find(|node| node.id == id))
            .and_then(|node| node.ips.first().cloned());
        drop(data);
        let Some(address) = address else { return };
        if let Some(host) = &self.host {
            let started = host
                .command("wl-copy")
                .stdin(address)
                .stdout(gnoblin::process::Stream::Discard)
                .stderr(gnoblin::process::Stream::Discard)
                .spawn();
            if let Err(error) = started {
                host.say(
                    LogLevel::Warn,
                    &format!("control-centre: the address could not be copied: {error}"),
                );
                return;
            }
        }
        let id = id.to_owned();
        self.tailscale_edit(&|state| state.copied = Some(id.clone()));
        // "Copied" stays for 1.8 s (`copiedFeedback`).
        if let (Some(host), Some(me)) = (&self.host, self.me.borrow().upgrade()) {
            let weak = Rc::downgrade(&me);
            let id = id.clone();
            let _ = host.after(1800, move |_| {
                if let Some(plugin) = weak.upgrade() {
                    plugin.tailscale_edit(&|state| {
                        if state.copied.as_deref() == Some(id.as_str()) {
                            state.copied = None;
                        }
                    });
                }
            });
        }
    }

    fn session_choose(&self, action: Option<SessionAction>) {
        // A hosted session's list stays pressable while a request runs, and Cancel closes the question at any time
        // (`SessionPower.qml:241-251, 160-164`).
        if !self.hosting.borrow().hosted && self.model.view.peek().session.busy {
            return;
        }
        self.hub.view(|view| {
            view.session.pending = action;
            view.session.error.clear();
        });
    }

    fn session_run(&self, action: SessionAction) {
        if self.hosting.borrow().hosted {
            self.session_ask(action);
            return;
        }
        if self.model.view.peek().session.busy || self.run.borrow().is_some() {
            return;
        }
        self.hub.view(|view| {
            view.session.busy = true;
            view.session.error.clear();
        });
        // The card is a popup of the same band and sits over the surfaces made before it: the overlay comes over it, so the
        // whole screen goes black as it does in the QML (where the overlay window is made after the card's).
        if let Some(handle) = self.handle() {
            for (_, stack) in self.fades.borrow().iter() {
                handle.raise(*stack);
            }
        }
        self.fade_to(1.0, FADE_OUT.as_secs_f64(), Curve::InOutCubic);
        *self.run.borrow_mut() = Some(Run {
            action,
            started: Instant::now(),
            asked: false,
            deadline: None,
        });
        if let Some(me) = self.me.borrow().upgrade() {
            me.watch_session();
        }
    }

    fn media(&self, action: CompactMediaAction) {
        let services = self.services.borrow();
        let id = self
            .model
            .data
            .peek()
            .player()
            .map(|player| player.id.clone());
        match action {
            CompactMediaAction::Player(step) => {
                let data = self.model.data.peek().clone();
                let count = data.players.len();
                if count > 0 {
                    let current = data
                        .player()
                        .and_then(|player| {
                            data.players.iter().position(|other| other.id == player.id)
                        })
                        .unwrap_or(0);
                    let next = (current as i64 + i64::from(step)).rem_euclid(count as i64) as usize;
                    let chosen = data.players[next].id.clone();
                    drop(services);
                    self.change_data(|data| data.selected_player = Some(chosen));
                }
            }
            other => {
                let Some(player) = id.as_deref().and_then(|id| services.player(id)) else {
                    return;
                };
                match other {
                    CompactMediaAction::PlayPause => {
                        let _ = player.toggle();
                    }
                    CompactMediaAction::Previous => {
                        let _ = player.previous();
                    }
                    CompactMediaAction::Next => {
                        let _ = player.next();
                    }
                    CompactMediaAction::Seek(position) => {
                        let _ = player.set_position(position);
                    }
                    CompactMediaAction::Player(_) => {}
                }
            }
        }
    }

    fn close(&self) {
        let Some(open) = self.open.borrow_mut().take() else {
            return;
        };
        if let Some(handle) = self.handle() {
            handle.close_popup(open.id);
        }
        self.left();
    }
}

/// How a key moves the Tailscale table's row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMove {
    Next,
    Previous,
    First,
    Last,
}

/// What a key does to the card (see [`Plugin::key_plan`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyPlan {
    Nothing,
    /// Close the card: Escape on the overview.
    Close,
    /// One step back: from the Tailscale page to the VPN page, from a page to the overview.
    Back,
    /// Drop the exit node that was chosen and not applied.
    ClearChoice,
    /// Empty the Tailscale search.
    ClearSearch,
    Row(RowMove),
    /// Choose the row the arrows are on.
    Choose,
}

/// What to do once the content has seen a key (decided from the state before it did).
type AfterKey = Box<dyn FnOnce()>;

/// A content that hears every key before the embed root does, and reports how tall its tree turned out.
struct Keyed {
    inner: EmbedContent,
    measured: Rc<Cell<f32>>,
    reported: f32,
    /// Decides what a key will do from the state before the content sees it, and answers what to do once it has.
    on_key: Box<dyn Fn(&str) -> AfterKey>,
    on_height: Box<dyn Fn(f32)>,
}

impl Content for Keyed {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        let follow = match input {
            Input::Key {
                key,
                pressed: true,
                repeat: false,
                ..
            } => Some((self.on_key)(key)),
            _ => None,
        };
        self.inner.input(input);
        if let Some(follow) = follow {
            follow();
        }
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let damage = self.inner.render(frame);
        let measured = self.measured.get();
        if measured > 0.0 && (measured - self.reported).abs() > 0.5 {
            self.reported = measured;
            (self.on_height)(measured);
        }
        damage
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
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

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}

/// What asks the compositor's session for a verb: the method's name and what to do with the answer (true when the compositor
/// accepted it). Answers whether the request went out.
pub type SessionCall = Rc<dyn Fn(&'static str, Box<dyn FnOnce(bool)>) -> bool>;

/// The call of a running plugin: `gnoblin.session`'s method on the compositor, answered on the plugin thread. With no host there is
/// no compositor to ask, and no request goes out.
fn host_session_call(host: Option<Host>) -> SessionCall {
    Rc::new(
        move |method: &'static str, answered: Box<dyn FnOnce(bool)>| {
            let Some(host) = &host else { return false };
            host.call_verb_with(session::CLASS, method, &[], move |answer| {
                answered(answer.error.is_none());
            })
            .is_ok()
        },
    )
}

thread_local! {
    /// The plugin's one instance. Every native plugin shares the compositor's plugin thread, but each library has its own
    /// thread-locals.
    static ACTIVE: RefCell<Option<Rc<Plugin>>> = const { RefCell::new(None) };
}

/// The plugin of this library, if it started.
pub fn active() -> Option<Rc<Plugin>> {
    ACTIVE.with(|active| active.borrow().clone())
}

impl Plugin {
    /// The generation retires: the timer, the child that keeps the machine awake and the workers end, and what the sources hold
    /// is let go.
    pub fn retire(&self) {
        if let Some(timer) = self.poll.borrow_mut().take() {
            let _ = timer.unsubscribe();
        }
        if let Some(mut child) = self.awake.borrow_mut().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.tx.shutdown();
        self.sources.borrow_mut().take();
        // The context holds the plugin as its actions: a cycle that ends here.
        self.ctx.borrow_mut().take();
    }
}

fn rect_of(args: &[Val]) -> Option<Rect> {
    let request = events::parse(args)?;
    let [x, y, width, height] = request.anchor;
    (width > 0.0 || height > 0.0).then(|| Rect::new(x, y, width, height))
}

/// The plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let hub = Hub::new(Model::new());
    let plugin = Plugin::new(Some(host.clone()), hub.clone(), prefs::state_dir());
    plugin.read_prefs();
    // The block's one setting: where the card runs. A session before a login, or over a locked one, shows only what it grants.
    let context = g.config().ok().and_then(|block| {
        block
            .get("context")
            .ok()
            .flatten()
            .and_then(|node| node.string().ok().map(str::to_owned))
    });
    match context.as_deref() {
        None | Some("desktop") => {}
        Some("locked" | "greeter" | "kiosk") => hub.data(|data| data.restricted = true),
        Some(other) => host.say(
            LogLevel::Warn,
            &format!(
                "control-centre: `context` is one of desktop, locked, greeter, kiosk, not `{other}`"
            ),
        ),
    }
    // The session manager's monitor is attached before any request can be made (`BsmDesktop.qml`).
    plugin.start_monitor();
    ACTIVE.with(|active| *active.borrow_mut() = Some(Rc::clone(&plugin)));
    bingux_shell_host::on_shutdown(|| {
        if let Some(plugin) = ACTIVE.with(|active| active.borrow_mut().take()) {
            plugin.retire();
        }
    });
    match sources::start(g, &hub) {
        Ok(started) => plugin.set_services(started),
        Err(error) => host.say(
            LogLevel::Warn,
            &format!("control-centre: the services could not be read: {error}"),
        ),
    }
    let installing = Rc::clone(&plugin);
    bingux_shell_host::start(g, move |shell| installing.install(shell))?;
    dock_edge::follow(&host, "control-centre", move |edge| {
        if let Some(plugin) = active() {
            plugin.follow_dock(&edge);
        }
    });
    crate::import::start(&host, prefs::state_dir());
    {
        let reading = host.clone();
        host.export("controls::layout-snapshot", move |_| {
            let answer = match crate::import::running_snapshot(&reading, &prefs::state_dir()) {
                Ok(snapshot) => snapshot,
                Err(error) => serde_json::json!({ "ok": false, "error": error }),
            };
            Ok(Val::Text(answer.to_string()))
        })?;
    }
    plugin.poll_link();
    {
        let polling = Rc::clone(&plugin);
        host.every(
            u32::try_from(LINK_EVERY.as_millis()).unwrap_or(5000),
            move |_| polling.poll_link(),
        )?;
    }
    host.on_event(panels::REQUEST, move |args| {
        let (Some(request), Some(plugin)) = (events::parse(args), active()) else {
            return Ok(());
        };
        plugin.request(request.action, rect_of(args), &request.output);
        Ok(())
    })?;
    panels::listen(
        &host,
        "control-centre",
        |panel| panel == events::PANEL,
        |_| {
            if let Some(plugin) = active() {
                plugin.other_opened();
            }
        },
    );
    host.export("controls::panel", move |args| {
        let Some(plugin) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        let action = match args.first() {
            Some(Val::Text(text)) => text.as_str(),
            _ => "toggle",
        };
        match action {
            "open" => plugin.request(Action::Open, None, ""),
            "close" => plugin.request(Action::Close, None, ""),
            "status" => {}
            _ => plugin.request(Action::Toggle, None, ""),
        }
        Ok(Val::Text(format!("{{\"open\":{}}}", plugin.is_open())))
    })?;
    host.export("controls::page", move |args| {
        let Some(plugin) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        let name = match args.first() {
            Some(Val::Text(text)) => text.clone(),
            _ => String::new(),
        };
        let input = matches!(args.get(1), Some(Val::Text(text)) if text == "--input");
        match Page::parse(&name) {
            Some(page) if page != Page::Session => {
                plugin.open_page(page, input);
                Ok(Val::Text(format!("{{\"open\":{}}}", plugin.is_open())))
            }
            _ => Ok(Val::Text(
                "unknown page: use network, bluetooth, audio, display, vpn, power or customise"
                    .to_owned(),
            )),
        }
    })?;
    Ok(())
}
