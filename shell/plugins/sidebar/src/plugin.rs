//! The plugin: the surfaces, what the compositor and the other plugins tell the controller, and what the controller tells them.
//!
//! The controller ([`Core`]) knows the sidebar's rules and not the host; this is where its parts meet it. [`install`] makes the
//! surfaces on any stage (the contract tests make them on Gnoblin's test compositor), and [`run`] adds what a running compositor
//! gives: the exports, the events, the full-screen windows and the preferences file. It hears `bingux.panel.opened` and `closed` for
//! `capture` and puts itself away (the pill, the edge sensor and the panel) while the capture selector is open.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

use bingux_shell_host::Say;
use bingux_shell_host::embed::{EmbedContent, menu_look, menu_tokens};
use bingux_shell_host::{
    Anchor, Attach, Band, Blur, Content, Handle, Hooks, Insets as HostInsets, LateWaker, Look,
    Margin, Outputs, PopupId, PopupMotion, PopupSpec, Rect, Shell, Size, Stage, SurfaceSpec,
};
use bingux_ui::desktop::AnchorRect;
use bingux_ui::embed::view::IntoElement;
use bingux_ui::embed::{Appearance, Shared};
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::art::ArtContent;
use crate::bodies::PaneBodies;
use crate::content::{PanelContent, PointerContent, output_rect};
use crate::core::{Cards, Core, Notify, Part, Setup};
use crate::face::{Actions, Face, SharedActions};
use crate::geometry::{Edge, Insets};
use crate::menu::{self, MenuRoot};
use crate::panel::Panel;
use crate::prefs::{self, Prefs};
use crate::saved::{self, Saved};
use crate::store::Store;
use crate::ui::{self, Bodies, Ctx};

thread_local! {
    /// The sidebar of this plugin. Every native plugin shares one thread, but each library has its own thread-locals: what the
    /// events and exports reach is here, and it is cleared when the generation retires.
    static ACTIVE: RefCell<Option<Rc<Sidebar>>> = const { RefCell::new(None) };
}

fn active() -> Option<Rc<Sidebar>> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// The sidebar: its controller.
pub struct Sidebar {
    core: Rc<RefCell<Core>>,
    events: Rc<Events>,
}

impl Sidebar {
    /// Runs `f` on the controller, if it is not already in a turn of its own.
    fn with<R>(&self, f: impl FnOnce(&mut Core, Instant) -> R) -> Option<R> {
        let mut core = self.core.try_borrow_mut().ok()?;
        Some(f(&mut core, Instant::now()))
    }

    pub fn core(&self) -> &Rc<RefCell<Core>> {
        &self.core
    }
}

/// What the tree asks of the sidebar.
struct UiActions {
    core: Weak<RefCell<Core>>,
}

impl UiActions {
    fn with(&self, f: impl FnOnce(&mut Core, Instant)) {
        if let Some(core) = self.core.upgrade()
            && let Ok(mut core) = core.try_borrow_mut()
        {
            f(&mut core, Instant::now());
        }
    }
}

impl Actions for UiActions {
    fn toggle_menu(&self, anchor: AnchorRect) {
        self.with(|core, now| {
            core.toggle_menu(
                Rect::new(
                    f64::from(anchor.x),
                    f64::from(anchor.y),
                    f64::from(anchor.width),
                    f64::from(anchor.height),
                ),
                now,
            );
        });
    }

    fn select(&self, panel: Panel) {
        self.with(|core, now| {
            core.select(panel, now);
        });
        self.close_menu();
    }

    fn set_edge(&self, edge: Edge) {
        self.with(|core, now| core.set_edge(edge, now));
    }

    fn close_menu(&self) {
        self.with(|core, _| core.close_menu());
    }

    fn add_task(&self, text: String) {
        self.with(|core, _| {
            core.change_tasks(|tasks| {
                tasks.add(&text);
            });
        });
    }

    fn toggle_task(&self, index: usize) {
        self.with(|core, _| core.change_tasks(|tasks| tasks.toggle(index)));
    }

    fn remove_task(&self, index: usize) {
        self.with(|core, _| core.change_tasks(|tasks| tasks.remove(index)));
    }
}

/// The insets and corner join go out as `bingux.sidebar.inset`.
struct Events {
    g: Gnoblin,
    /// What the panels show, once it is made (it needs the controller's task list, which needs these events).
    bodies: RefCell<Option<Rc<dyn Bodies>>>,
    /// The chord that closes the sidebar. The compositor matches it against its own modifier state (a node's key events carry
    /// none), and takes it from the window that would get it, so it is claimed only while the sidebar is open and no window has
    /// the keyboard: the panel holds it.
    chord: RefCell<Option<gnoblin::Binding>>,
    /// Whether the sidebar is open.
    open: std::cell::Cell<bool>,
}

impl Events {
    /// Claims the chord when the sidebar is open and no window has the keyboard, and gives it back otherwise.
    fn refresh_chord(&self) {
        let window_has_keyboard = self
            .g
            .input()
            .and_then(|input| input.primary())
            .and_then(|seat| seat.focused_client())
            .is_ok_and(|client| client.is_some());
        if let Some(binding) = self.chord.borrow().as_ref() {
            let _ = binding.set_enabled(self.open.get() && !window_has_keyboard);
        }
    }
}

impl Notify for Events {
    fn opened(&self, open: bool) {
        self.open.set(open);
        self.refresh_chord();
    }

    fn loaded(&self, panel: Panel) {
        if let Some(bodies) = self.bodies.borrow().as_ref() {
            bodies.loaded(panel);
        }
    }

    fn rows_gone(&self) {
        if let Some(bodies) = self.bodies.borrow().as_ref() {
            bodies.rows_gone();
        }
    }

    fn insets(&self, connector: &str, insets: Insets, corner: u32) {
        let args = bingux_shell_host::inset::args(connector, host_insets(insets, corner));
        if let Err(error) = self.g.emit_event(bingux_shell_host::inset::EVENT, &args) {
            self.g.host().say(
                LogLevel::Warn,
                &format!("sidebar: the insets were not sent: {error}"),
            );
        }
    }
}

fn host_insets(insets: Insets, corner: u32) -> HostInsets {
    HostInsets {
        left: insets.left,
        right: insets.right,
        top: insets.top,
        bottom: 0,
        corner,
    }
}

/// A notify for a stage with no compositor behind it: the contract tests read what it was told.
pub struct Silent;

impl Notify for Silent {
    fn insets(&self, _connector: &str, _insets: Insets, _corner: u32) {}
}

/// The content menu's popup: opens under the picker, closes on a second press, an outside press, Escape or a choice.
struct MenuCards {
    handle: Handle,
    core: Weak<RefCell<Core>>,
    face: Shared<Face>,
    actions: SharedActions,
    open: Rc<Cell<Option<PopupId>>>,
}

impl MenuCards {
    /// The menu went, however it ended: the controller hears it and the picker is unselected.
    fn forgotten(core: &Weak<RefCell<Core>>, open: &Cell<Option<PopupId>>) {
        open.set(None);
        if let Some(core) = core.upgrade()
            && let Ok(mut core) = core.try_borrow_mut()
        {
            core.menu_changed(false);
        }
    }
}

impl Cards for MenuCards {
    fn toggle_menu(&self, anchor: Rect, output: Rect) -> bool {
        if let Some(id) = self.open.take() {
            self.handle.close_popup(id);
            return false;
        }
        let rows = self.face.get().panels.len();
        let (width, height) = (f64::from(menu::WIDTH), f64::from(menu::height(rows)));
        // `ShellPopup` keeps the card 8 px from the output's sides, under the bar's room, and over the dock's (`:243-244`).
        let x = anchor.x.clamp(
            output.x + 8.0,
            (output.x + output.width - width - 8.0).max(output.x + 8.0),
        );
        let bottom = output.y + output.height - 112.0 - height;
        let y = (anchor.y + anchor.height + 4.0)
            .min(bottom)
            .max(output.y + 40.0);
        let caps = self.handle.caps();
        let (face, actions) = (self.face.clone(), Rc::clone(&self.actions));
        let mut content = EmbedContent::new(
            move || {
                MenuRoot {
                    face: face.clone(),
                    actions: Rc::clone(&actions),
                }
                .into_element()
            },
            (width as f32, height as f32),
            1.0,
            Appearance::default(),
        );
        // The card's look follows the desktop's scheme and accent while it is up.
        content.follow_look(menu_look);
        let mut spec = PopupSpec::new("bingux-sidebar-menu", anchor, (width, height));
        spec.rect = Some(Rect::new(x.round(), y.round(), width, height));
        spec.look = content.look(&caps);
        spec.motion = menu_motion(&Appearance::default(), &caps);
        // `ShellPopup` grows the card from 0.9 about the middle of its top edge.
        spec.zoom_from = Some(f64::from(bingux_ui::style::Desk::POPUP_INITIAL_SCALE));
        let (core, open) = (self.core.clone(), Rc::clone(&self.open));
        let (core_close, open_close) = (self.core.clone(), Rc::clone(&self.open));
        spec.hooks = Hooks {
            on_open: None,
            on_keyboard: None,
            on_dismiss: Some(Rc::new(move || Self::forgotten(&core, &open))),
            on_close: Some(Rc::new(move || Self::forgotten(&core_close, &open_close))),
        };
        let id = self.handle.open_popup(spec, Box::new(content));
        self.open.set(Some(id));
        true
    }

    fn close_menu(&self) {
        if let Some(id) = self.open.take() {
            self.handle.close_popup(id);
        }
    }
}

/// The panel's node look: the blur behind the bar's glass, where the renderer draws one.
fn panel_look(_appearance: &Appearance, caps: &bingux_shell_host::Caps) -> Look {
    Look {
        blur: caps.program.then(Blur::default),
        ..Look::default()
    }
}

/// How the content menu moves: it fades in over 160 ms (growing from 0.9, see `spec.zoom_from`) and out over 120 ms, and not at all
/// when motion is off.
fn menu_motion(appearance: &Appearance, caps: &bingux_shell_host::Caps) -> Option<PopupMotion> {
    let chrome = bingux_ui::desktop::PopupChrome::of(&menu_tokens(appearance, caps));
    (chrome.open_ms > 0 || chrome.close_ms > 0).then(|| PopupMotion {
        seconds: chrome.open_ms as f64 / 1000.0,
        curve: bingux_shell_host::Curve::OutCubic,
        slide: 0.0,
        close: Some((
            chrome.close_ms as f64 / 1000.0,
            bingux_shell_host::Curve::OutCubic,
        )),
    })
}

/// The room a surface of the sidebar starts in, before the controller places it.
fn spec(name: &str, anchor: Anchor, width: u32, height: u32) -> SurfaceSpec {
    let mut spec = SurfaceSpec::new(name, Band::Overlay, anchor, Size { width, height });
    spec.outputs = Outputs::Primary;
    spec
}

const TOP_RIGHT: Anchor = Anchor {
    top: true,
    right: true,
    bottom: false,
    left: false,
};

/// What makes a surface's content once the surface is attached.
type MakeContent = Box<dyn Fn(&Attach) -> Box<dyn Content>>;

/// Makes the sidebar's surfaces on `shell` and wires the controller to them.
pub fn install<S: Stage>(shell: &mut Shell<S>, core: &Rc<RefCell<Core>>, bodies: Rc<dyn Bodies>) {
    let handle = shell.handle();
    let (face, parts, slots) = {
        let core = core.borrow();
        (core.face.clone(), Rc::clone(&core.parts), core.slots())
    };
    let actions: SharedActions = Rc::new(UiActions {
        core: Rc::downgrade(core),
    });
    let cards = Rc::new(MenuCards {
        handle: handle.clone(),
        core: Rc::downgrade(core),
        face: face.clone(),
        actions: Rc::clone(&actions),
        open: Rc::new(Cell::new(None)),
    });
    core.borrow_mut().attach(handle.clone(), cards);

    let mut add = |part: Part, spec: SurfaceSpec, make: MakeContent| {
        let node_parts = Rc::clone(&parts);
        let id = shell.add_surface(
            spec,
            Box::new(move |attach: &Attach| {
                node_parts.set_node(part, attach.node);
                make(attach)
            }),
        );
        parts.set_surface(part, id);
        // Nothing shows until the controller says so.
        handle.set_surface_visible(id, false);
    };

    // The panel: the bar's glass over a blur, clipped to its output (below the bar for the top edge).
    let panel_core = Rc::clone(core);
    let panel = {
        let mut panel = spec(
            "bingux-sidebar",
            Anchor {
                top: true,
                bottom: true,
                right: true,
                left: false,
            },
            384,
            0,
        );
        panel.clip = Some(Margin::default());
        panel
    };
    let placed = Rc::clone(&bodies);
    let panel_parts = Rc::clone(&parts);
    let ctx = Ctx::new(face.clone(), Rc::clone(&actions), bodies);
    add(
        Part::Panel,
        panel,
        Box::new(move |attach: &Attach| {
            let caps = attach.handle.caps();
            if let Ok(mut core) = panel_core.try_borrow_mut() {
                core.output(
                    &attach.output.connector,
                    output_rect(&attach.output),
                    !caps.program,
                    Instant::now(),
                );
            }
            placed.attached(
                bingux_shell_panes::tooltip::Place {
                    handle: attach.handle.clone(),
                    connector: attach.output.connector.clone(),
                    output: output_rect(&attach.output),
                },
                Rc::clone(&panel_parts),
            );
            let reader = ctx.clone();
            let shared = face.clone();
            let mut inner = EmbedContent::new(
                move || ui::scoped(&shared, &reader),
                (attach.tile.width as f32, attach.tile.height as f32),
                attach.output.scale,
                Appearance::default(),
            );
            // The bar's glass: a blur behind it where the renderer draws one, kept in step with the desktop's appearance.
            inner.follow_look(panel_look);
            Box::new(PanelContent::new(inner, Rc::clone(&panel_core)))
        }),
    );

    let sensor_core = Rc::clone(core);
    let sensor = spec("bingux-sidebar-edge", TOP_RIGHT, GRAB, GRAB);
    add(
        Part::Sensor,
        SurfaceSpec {
            draws: false,
            ..sensor
        },
        Box::new(move |_| Box::new(PointerContent::new(Rc::clone(&sensor_core), Part::Sensor))),
    );
    let grab_core = Rc::clone(core);
    let grab = spec("bingux-sidebar-grab", TOP_RIGHT, 16, 72);
    add(
        Part::Grab,
        SurfaceSpec {
            draws: false,
            ..grab
        },
        Box::new(move |_| Box::new(PointerContent::new(Rc::clone(&grab_core), Part::Grab))),
    );

    let drawn = |name: &str, anchor: Anchor, width: u32, height: u32| SurfaceSpec {
        input: false,
        ..spec(name, anchor, width, height)
    };
    let pill = slots.pill;
    add(
        Part::Pill,
        drawn("bingux-sidebar-pill", TOP_RIGHT, 24, 72),
        Box::new(move |_| Box::new(ArtContent::new(std::rc::Rc::clone(&pill)))),
    );
    for (part, name, slot) in [
        (
            Part::CornerLeft,
            "bingux-sidebar-corner-left",
            Rc::clone(&slots.corners[0]),
        ),
        (
            Part::CornerRight,
            "bingux-sidebar-corner-right",
            Rc::clone(&slots.corners[1]),
        ),
    ] {
        add(
            part,
            drawn(name, TOP_RIGHT, 1, 1),
            Box::new(move |_| Box::new(ArtContent::new(Rc::clone(&slot)))),
        );
    }
    let line = slots.line;
    let mut outline = drawn("bingux-sidebar-line", TOP_RIGHT, 1, 1);
    outline.clip = Some(Margin::default());
    add(
        Part::Line,
        outline,
        Box::new(move |_| Box::new(ArtContent::new(Rc::clone(&line)))),
    );
}

/// How wide the edge sensor is at rest (`Theme.gap`).
const GRAB: u32 = 8;

fn text(args: &[Val], at: usize) -> Option<&str> {
    match args.get(at) {
        Some(Val::Text(text)) => Some(text),
        _ => None,
    }
}

/// The exports a shortcut or a script calls (`gnoblinctl plugin call sidebar::toggle`).
fn export(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    for (name, run) in [
        ("sidebar::open", Core::open as fn(&mut Core, Instant)),
        ("sidebar::hide", Core::hide),
        ("sidebar::toggle", Core::toggle),
    ] {
        host.export(name, move |_| {
            if let Some(sidebar) = active() {
                sidebar.with(run);
            }
            Ok(Val::Text("ok".to_owned()))
        })?;
    }
    host.export("sidebar::select", move |args| {
        let Some(panel) = text(args, 0).and_then(Panel::named) else {
            return Ok(Val::Text("sidebar::select takes a panel id".to_owned()));
        };
        if let Some(sidebar) = active() {
            sidebar.with(|core, now| core.select(panel, now));
        }
        Ok(Val::Text("ok".to_owned()))
    })?;
    host.export("sidebar::edge", move |args| {
        let Some(edge) = text(args, 0).and_then(Edge::named) else {
            return Ok(Val::Text(
                "sidebar::edge takes left, top or right".to_owned(),
            ));
        };
        if let Some(sidebar) = active() {
            sidebar.with(|core, now| core.set_edge(edge, now));
        }
        Ok(Val::Text("ok".to_owned()))
    })?;
    host.export("sidebar::status", move |_| {
        let status = active()
            .and_then(|sidebar| sidebar.with(|core, now| core.status(now)))
            .map_or_else(|| "{}".to_owned(), |status| status.to_string());
        Ok(Val::Text(status))
    })?;
    // The window the QML popped out into is not a thing a plugin can make (`design/surfaces/sidebar.md`, "Pop-out").
    for name in ["sidebar::popout", "sidebar::dock"] {
        host.export(name, move |_| {
            Ok(Val::Text(
                "the sidebar does not pop out into a window".to_owned(),
            ))
        })?;
    }
    Ok(())
}

/// Whether a window is full screen on `output` (`fullscreenWindow`): not minimised, and its middle is on the output.
fn fullscreen_on(g: &Gnoblin, output: Rect) -> bool {
    let Ok(list) = g.clients().and_then(|clients| clients.to_list()) else {
        return false;
    };
    list.iter().any(|client| {
        client.fullscreen().unwrap_or(false)
            && !client.minimised().unwrap_or(false)
            && match (client.x(), client.y(), client.width(), client.height()) {
                (Ok(x), Ok(y), Ok(width), Ok(height)) => {
                    let (cx, cy) = (x + width / 2.0, y + height / 2.0);
                    cx >= output.x
                        && cx < output.x + output.width
                        && cy >= output.y
                        && cy < output.y + output.height
                }
                _ => false,
            }
    })
}

/// What the compositor and the other plugins tell the controller.
fn subscribe(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    let look = {
        let g = g.clone();
        move || {
            if let Some(sidebar) = active() {
                let output = sidebar.core.try_borrow().map(|core| core.output_box());
                if let Ok(output) = output {
                    let fullscreen = fullscreen_on(&g, output);
                    sidebar.with(|core, now| core.set_fullscreen(fullscreen, now));
                }
            }
        }
    };
    let on_property = look.clone();
    host.on_window_property_changed("fullscreen", move |_, _, _| on_property())?;
    // A window that gains or loses the keyboard decides whether the close chord is the panel's.
    host.on_window_property_changed("focused", move |_, _, _| {
        if let Some(sidebar) = active() {
            sidebar.events.refresh_chord();
        }
    })?;
    host.on_window_property_changed("minimised", {
        let look = look.clone();
        move |_, _, _| look()
    })?;
    host.on_node_created("window", {
        let look = look.clone();
        move |_, _| look()
    })?;
    host.on_node_destroyed("window", {
        let look = look.clone();
        move |_, _| look()
    })?;
    // The capture selector takes the input while it is open: the pill and the edge sensor go and the panel hears nothing
    // (`shell.qml:170`, `inputSuspended: captureTool.opened`; `TerminalSidebar.qml:667-668,678,1135`).
    bingux_shell_host::panels::follow(
        host,
        "sidebar",
        bingux_shell_host::panels::CAPTURE_PANEL,
        |opened| {
            if let Some(sidebar) = active() {
                sidebar.with(|core, at| core.set_suspended(opened, at));
            }
        },
    );
    // A plugin that starts after the sidebar asks for the insets it missed.
    host.on_event(bingux_shell_host::inset::REQUEST, move |_| {
        if let Some(sidebar) = active() {
            sidebar.with(|core, _| core.send_insets());
        }
        Ok(())
    })?;
    // The preferences file: looked at when the config may have changed, which is a stat of one file.
    let seen = Rc::new(RefCell::new(prefs::stamp(&prefs::file())));
    bingux_shell_host::follow::on_config_touched(host, move || {
        let now = prefs::stamp(&prefs::file());
        if *seen.borrow() == now {
            return;
        }
        *seen.borrow_mut() = now;
        if let (Ok(loaded), Some(sidebar)) = (Prefs::load(), active()) {
            sidebar.with(|core, at| core.preferences(loaded, at));
        }
    })?;
    Ok(())
}

/// Whether motion is skipped (`BINGUX_REDUCED_MOTION`).
fn reduced_motion() -> bool {
    std::env::var("BINGUX_REDUCED_MOTION").is_ok_and(|value| value == "1")
}

/// Runs the plugin until the compositor stops it.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let prefs = Prefs::load().unwrap_or_default();
    let mut saved = Saved::load(&saved::file());
    // The window the QML popped the sidebar out into does not exist here: it is docked.
    saved.detached = false;
    let store = match Store::start() {
        Ok(store) => Rc::new(store),
        Err(error) => {
            g.host().say(
                LogLevel::Warn,
                &format!("sidebar: the writer could not start, so nothing is remembered: {error}"),
            );
            return Ok(());
        }
    };
    let events = Rc::new(Events {
        g: g.clone(),
        bodies: RefCell::new(None),
        chord: RefCell::new(None),
        open: std::cell::Cell::new(false),
    });
    match g.input().and_then(|input| input.primary()) {
        Ok(seat) => {
            let bound = seat.bind_with(
                "Control+Shift+F12",
                Some(|_: &Gnoblin, _event| {
                    if let Some(sidebar) = active() {
                        sidebar.with(Core::hide);
                    }
                    Ok(true)
                }),
                None,
            );
            match bound {
                Ok(binding) => {
                    // Claimed only while the sidebar is open.
                    let _ = binding.set_enabled(false);
                    *events.chord.borrow_mut() = Some(binding);
                }
                Err(error) => g.host().say(
                    LogLevel::Warn,
                    &format!("sidebar: Ctrl+Shift+F12 cannot be bound, so it does not close the sidebar: {error}"),
                ),
            }
        }
        Err(error) => g.host().say(
            LogLevel::Warn,
            &format!("sidebar: the seat is not available, so Ctrl+Shift+F12 does not close the sidebar: {error}"),
        ),
    }
    let wake = LateWaker::new();
    let core = Rc::new(RefCell::new(Core::new(Setup {
        prefs,
        saved,
        reduced: reduced_motion(),
        store: Rc::clone(&store),
        tasks: {
            let base = crate::ini::Ini::load(&crate::tasks::file());
            (crate::tasks::Tasks::from_ini(&base), base)
        },
        notify: events.clone(),
        now: Instant::now(),
    })));
    let sidebar = Rc::new(Sidebar {
        core: Rc::clone(&core),
        events: Rc::clone(&events),
    });
    let closing = Rc::clone(&store);
    bingux_shell_host::on_shutdown(move || {
        ACTIVE.with(|active| active.borrow_mut().take());
        // The end of the session ends the process as soon as this thread returns, and the writer's thread with it: a note typed a
        // moment ago is in its file first. Nothing queued, nothing to wait for; a reload leaves the process running, where the
        // old thread would finish alone and this is just as short.
        closing.finish_within(bingux_shell_host::SHUTDOWN_WAIT);
    });
    let bodies: Rc<dyn Bodies> = Rc::new(PaneBodies::new(
        g,
        wake.clone(),
        store,
        core.borrow().tasks.clone(),
    ));
    *events.bodies.borrow_mut() = Some(Rc::clone(&bodies));
    let installing = Rc::clone(&core);
    bingux_shell_host::start(g, move |shell| {
        shell.bind(&wake);
        let drained = Rc::clone(&bodies);
        shell.on_wake(move || drained.drain());
        install(shell, &installing, bodies);
        // Whatever the workers made before the shell existed.
        wake.wake();
    })?;
    ACTIVE.with(|active| *active.borrow_mut() = Some(sidebar));
    export(g)?;
    subscribe(g)
}
