//! The plugin: the dock's model on the host's surfaces.
//!
//! On the output the top bar is on (the primary one) the dock is three surfaces at the top band, none of which the QML had as
//! such: the **dock** itself, a node exactly as wide as its tiles that the host rounds, outlines and blurs; the **gap**, an
//! invisible strip under it down to the output's edge that takes the input the QML's input region took there (a click on the
//! last pixel row still hits a tile); and the **zone**, which draws nothing and reserves the room the QML's layer reserved.
//! The tooltip, the icon that follows a drag and the icon that grows when an app starts are free cards ([`cards`](crate::cards)).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::popups::{MenuAction, Menus};
use bingux_shell_host::dock_edge::{Edge as DockEdge, Publisher};
use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::panels;
use bingux_shell_host::ready::Ready;
use bingux_shell_host::sound::Sound;
use bingux_shell_host::{
    Anchor, Attach, Band, Blur, Border, Button, Caps, Content, Cursor, Damage, Edge, Frame, Handle,
    Input, Look, Margin, OutputInfo, Outputs, Rect, Rgba, Say, Shell, Size, SurfaceId, SurfaceSpec,
    Waker, Woken, Worker,
};
use bingux_ui::desktop::{
    DockChrome, DockStrip, desktop_scope, dock_strip, filled_dock_strip, flat_desktop_scope,
};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{IntoElement, State, WritableUtils};
use bingux_ui::platform::apps::{self, Dirs};
use bingux_ui::theme::Tokens;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::apps::Apps;
use crate::cards::{self, DragIcon, Tooltip};
use crate::config::Prefs;
use crate::dock::Dock;
use crate::effects::{Effect, FolderCard, Place, TooltipCard};
use crate::foldercard::Event as CardEvent;
use crate::folderhost::{FolderHost, Heard};
use crate::live::{Backend, Live};
use crate::pointer::Button as DockButton;

/// The role the session manager waits for.
pub const ROLE: &str = "dock";

/// How long the dock's worker goes without a look at the preferences files when nothing told it the config changed.
const POLL: Duration = Duration::from_secs(5);
/// The least time between two turns of a motion: 60 a second.
const FRAME: Duration = Duration::from_millis(16);
const POLL_APPS: Duration = Duration::from_secs(2);
/// How often the installed Steam games are read again (`Dock.qml`: a five minute timer), besides at start-up and when the installed
/// applications change.
const STEAM_EVERY: Duration = Duration::from_secs(300);
/// How often a player card's playhead moves under reduced motion (`MediaControls.qml:143-146`: a one second timer). Otherwise
/// it moves every frame, as the QML's frame animation does (`MediaControls.qml:139-142`).
const PLAYHEAD_REDUCED: Duration = Duration::from_millis(1000);

/// A tick that took more of the thread's CPU time than this is logged with where it went (`dock-laps`).
const LAPS_FLOOR: Duration = Duration::from_millis(2);

thread_local! {
    /// The thread's CPU time at the last lap, and the laps of the tick that is running: `(what, microseconds)`.
    static LAPS: RefCell<(Duration, Vec<(&'static str, u128)>)> = const { RefCell::new((Duration::ZERO, Vec::new())) };
}

/// Starts a tick's laps.
fn laps_begin() {
    LAPS.with(|laps| {
        let mut laps = laps.borrow_mut();
        laps.0 = bingux_shell_host::timing::thread_cpu();
        laps.1.clear();
    });
}

/// Names the CPU time spent since the last lap `what`. A lap outside a tick is kept until the next one starts, a few at most.
fn lap(what: &'static str) {
    LAPS.with(|laps| {
        let mut laps = laps.borrow_mut();
        let now = bingux_shell_host::timing::thread_cpu();
        let spent = now.saturating_sub(laps.0).as_micros();
        laps.0 = now;
        if laps.1.len() < 48 {
            laps.1.push((what, spent));
        }
    });
}

/// Logs the laps of the tick that ran, with their sum, when it took [`LAPS_FLOOR`] of CPU time or more: where the time of a slow
/// turn went, in the dock's own steps (`design/shell.md`, "Native plugins").
fn laps_log(host: &Host, what: &str) {
    LAPS.with(|laps| {
        let laps = laps.borrow();
        let total: u128 = laps.1.iter().map(|(_, spent)| spent).sum();
        if total >= LAPS_FLOOR.as_micros() {
            let parts: Vec<String> = laps
                .1
                .iter()
                .filter(|(_, spent)| *spent >= 100)
                .map(|(name, spent)| format!("{name}={spent}"))
                .collect();
            host.say(
                LogLevel::Info,
                &format!("dock-laps {what} total_us={total} {}", parts.join(" ")),
            );
        }
    });
}

/// Where the surfaces are, as last told to the host.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Applied {
    width: u32,
    height: u32,
    left: u32,
    bottom: u32,
    zone: u32,
}

struct Surfaces {
    pill: Option<SurfaceId>,
    gap: Option<SurfaceId>,
    zone: Option<SurfaceId>,
    handle: Option<Handle>,
    node: Option<bingux_shell_host::Nid>,
    applied: Applied,
    /// Whether the pill's node is shown.
    shown: bool,
    /// Whether the three surfaces are shown at all: `desktop.dock` is on (the QML's `visible: startupReady && dockEnabled`).
    enabled: bool,
    /// Whether the zone reserves its room (as its size says), as last told to the host.
    reserved: bool,
}

/// The plugin.
pub struct Plugin {
    dock: RefCell<Dock>,
    backend: Rc<dyn Backend>,
    host: Host,
    /// The `minimise_target` last written to each window, so a window is written when its tile moved.
    targets: RefCell<std::collections::BTreeMap<u64, [f64; 4]>>,
    strip: State<DockStrip>,
    /// Whether the strip is drawn in the flat palette: the renderer has no blur, as under the QML's software rendering.
    flat: State<bool>,
    surfaces: RefCell<Surfaces>,
    tooltip: RefCell<Option<Rc<Tooltip>>>,
    drag_icon: RefCell<Option<Rc<DragIcon>>>,
    /// The menus of the primary output, once its node exists.
    menus: RefCell<Option<Menus>>,
    /// The open folder's card.
    folder: RefCell<Option<FolderHost>>,
    /// When the players were last read for an app menu that is open.
    media_read: Cell<Instant>,
    /// The host's waker, kept for the menus' roots.
    waker: RefCell<Option<Waker>>,
    /// The primary output, as the host last said it.
    output: RefCell<Option<OutputInfo>>,
    /// The whole of that output, the place the tooltip, the menus and the folder card keep to.
    whole: Cell<Place>,
    caps: Cell<Caps>,
    /// Whether the dock has been told the first data is in.
    started: Cell<bool>,
    /// When the model last ran: the next frame of a motion is 16 ms after it.
    last_turn: Cell<Instant>,
    ready: Option<Ready>,
    /// The dock's top edge as the other plugins read it (`bingux_shell_host::dock_edge`), once the plugin runs.
    edge: RefCell<Option<Publisher>>,
    /// Whether starting the publisher was refused (a core that predates exports): it is not tried, and not logged, on every change.
    edge_refused: Cell<bool>,
}

thread_local! {
    /// Every native plugin shares one thread but each library has its own thread-locals, so what its workers answer to is one.
    static ACTIVE: RefCell<Option<Rc<Plugin>>> = const { RefCell::new(None) };
}

fn active() -> Option<Rc<Plugin>> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// A row of a menu asked for something: it is done on the plugin's next turn, outside the menu's root.
pub fn menu_acted() {
    if let Some(plugin) = active() {
        let _ = plugin.host.after(0, |_| {
            if let Some(plugin) = active() {
                plugin.drain_menu_actions();
            }
        });
    }
}

/// The folder's card asked for something: it is done on the plugin's next turn, outside the card's content.
pub fn folder_acted() {
    if let Some(plugin) = active() {
        let _ = plugin.host.after(0, |_| {
            if let Some(plugin) = active() {
                plugin.drain_folder();
            }
        });
    }
}

/// A program the dock started said it could not start the app. Runs on the plugin's thread.
pub fn launch_failed(group: &str, serial: u64, message: &str) {
    if let Some(plugin) = active() {
        plugin
            .dock
            .borrow_mut()
            .launch_failed(group, serial, message, Instant::now());
        plugin.changed(Instant::now());
    }
}

impl Plugin {
    pub fn new(
        host: &Host,
        backend: Rc<dyn Backend>,
        prefs: Prefs,
        ready: Option<Ready>,
    ) -> Rc<Self> {
        let now = Instant::now();
        let output = Place {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let dock = Dock::new(output, prefs, false, now);
        let strip = State::create_global(DockStrip {
            icon: 56.0,
            item: 72.0,
            width: 0.0,
            height: 88.0,
            origin: 8.0,
            tiles: Vec::new(),
            divider: None,
            accent: None,
        });
        Rc::new(Self {
            dock: RefCell::new(dock),
            backend,
            host: host.clone(),
            targets: RefCell::default(),
            strip,
            flat: State::create_global(false),
            surfaces: RefCell::new(Surfaces {
                pill: None,
                gap: None,
                zone: None,
                handle: None,
                node: None,
                applied: Applied::default(),
                enabled: true,
                reserved: true,
                shown: false,
            }),
            menus: RefCell::new(None),
            folder: RefCell::new(None),
            media_read: Cell::new(now),
            waker: RefCell::new(None),
            output: RefCell::new(None),
            whole: Cell::new(Place::default()),
            tooltip: RefCell::new(None),
            drag_icon: RefCell::new(None),
            caps: Cell::new(Caps::default()),
            started: Cell::new(false),
            last_turn: Cell::new(Instant::now()),
            ready,
            edge: RefCell::new(None),
            edge_refused: Cell::new(false),
        })
    }

    /// Logs a step of a menu's way to the screen, with the host's clock, when the shell is timing (`BINGUX_SHELL_TIMING=1`).
    fn trace(&self, step: &str) {
        if bingux_shell_host::timing::mode_from_env() == bingux_shell_host::timing::Mode::Every {
            self.host.say(
                LogLevel::Info,
                &format!(
                    "dock-menu step={step} mono_us={}",
                    bingux_shell_host::timing::mono_us()
                ),
            );
        }
    }

    /// Carries out what the model asked of a popup: the app menu over a tile, a folder's menu, and the folder's card.
    pub fn popup_effect(self: &Rc<Self>, effect: Effect) {
        let now = Instant::now();
        if let Effect::Folder(card) = effect {
            self.folder_effect(card, now);
            return;
        }
        let mut menus = self.menus.borrow_mut();
        let Some(menus) = menus.as_mut() else {
            return;
        };
        match effect {
            Effect::AppMenu { group, tile } => {
                self.trace("app-menu-effect");
                let data = self.dock.borrow().app_menu(&group);
                self.trace("app-menu-data");
                if let Some(data) = data {
                    menus.open_app(&data, tile, now);
                    self.trace("app-menu-root");
                }
            }
            Effect::CloseAppMenu => menus.close(),
            Effect::FolderMenu { folder, at } => {
                self.trace("folder-menu-effect");
                menus.open_folder(&folder, at, now);
                self.trace("folder-menu-root");
            }
            _ => {}
        }
    }

    // ---- the folder's card -------------------------------------------------------------------------------------------

    /// Opens, closes and turns the page of the folder's card.
    fn folder_effect(self: &Rc<Self>, card: FolderCard, now: Instant) {
        match card {
            FolderCard::Close => self.close_folder_card(),
            FolderCard::Page(page) => {
                if let Some(open) = self.folder.borrow().as_ref() {
                    open.go_to_page(page, now);
                }
            }
            FolderCard::Open { folder, intent } => {
                if let Some(open) = self.folder.borrow().as_ref()
                    && open.folder() == folder
                {
                    open.apply(intent, now);
                    return;
                }
                self.close_folder_card();
                let Some(handle) = self.surfaces.borrow().handle.clone() else {
                    return;
                };
                let (data, tile, flight, surface_top, reduced) = {
                    let dock = self.dock.borrow();
                    let (Some(data), Some(tile)) = (
                        dock.folder_card_data(&folder),
                        dock.folder_tile(&folder, now),
                    ) else {
                        return;
                    };
                    (
                        data,
                        tile,
                        dock.folder_flight(&folder, now),
                        dock.surface_rect(now).y,
                        dock.reduced,
                    )
                };
                let host = FolderHost::open(
                    &handle,
                    self.output_rect(),
                    &folder,
                    intent,
                    data,
                    flight,
                    tile,
                    surface_top,
                    reduced,
                    now,
                );
                let (place, anchor) = host.place();
                self.dock
                    .borrow_mut()
                    .folder_dock()
                    .place_card(Some(place), anchor);
                *self.folder.borrow_mut() = Some(host);
            }
        }
    }

    fn close_folder_card(&self) {
        if let Some(open) = self.folder.borrow_mut().take() {
            open.close();
        }
        self.dock.borrow_mut().folder_dock().place_card(None, 0.0);
    }

    /// What the card asked of the dock, done on the plugin's own turn.
    pub fn drain_folder(self: &Rc<Self>) {
        let (heard, origin, folder) = {
            let open = self.folder.borrow();
            let Some(open) = open.as_ref() else {
                return;
            };
            (open.take_heard(), open.origin(), open.folder().to_owned())
        };
        let now = Instant::now();
        for heard in heard {
            match heard {
                Heard::Dismissed => {
                    self.close_folder_card();
                    self.dock.borrow_mut().folder_closed();
                }
                Heard::Card(event) => self.folder_event(&folder, origin, event, now),
            }
        }
        self.settle(now);
    }

    fn folder_event(&self, folder: &str, origin: (f64, f64), event: CardEvent, now: Instant) {
        let global = |(x, y): (f64, f64)| (origin.0 + x, origin.1 + y);
        let mut dock = self.dock.borrow_mut();
        match event {
            CardEvent::Activate(app) => {
                dock.toggle_member(&app, now);
                dock.close_folder();
            }
            CardEvent::Remove(app) => {
                dock.remove_from_folder(folder, &app, None, now);
            }
            CardEvent::MoveTo(app, index) => {
                dock.move_in_folder(folder, &app, index, now);
            }
            CardEvent::Recolour(colour) => {
                dock.recolour_folder(folder, &colour, now);
            }
            CardEvent::Ungroup => {
                dock.ungroup_folder(folder, now);
            }
            CardEvent::Rename(name) => {
                dock.rename_folder(folder, &name, now);
            }
            CardEvent::MemberOver(at) => dock.member_drag(at.map(global), now),
            CardEvent::MemberDropped(app, at) => {
                let (x, y) = global(at);
                dock.finish_member_drag(folder, &app, x, y, now);
            }
            CardEvent::Close => dock.close_folder(),
            CardEvent::CommitRename => {}
        }
    }

    /// Keeps the card in step with the dock: what it holds, where its tile is, and the drag of the dock over it.
    fn sync_folder(&self, now: Instant) {
        let folder = self.folder.borrow();
        let Some(open) = folder.as_ref() else {
            return;
        };
        let (data, tile, surface_top, drag) = {
            let dock = self.dock.borrow();
            (
                dock.folder_card_data(open.folder()),
                dock.folder_tile(open.folder(), now),
                dock.surface_rect(now).y,
                dock.dock_drag_pointer(),
            )
        };
        let (Some(data), Some(tile)) = (data, tile) else {
            // The folder is gone (emptied, ungrouped) or its tile has: the card goes with it.
            drop(folder);
            self.close_folder_card();
            self.dock.borrow_mut().folder_dock().set_open(None);
            return;
        };
        open.sync(data, tile, surface_top, now);
        let (place, anchor) = open.place();
        let mut dock = self.dock.borrow_mut();
        dock.folder_dock().place_card(Some(place), anchor);
        let over = drag.and_then(|(_, pointer)| {
            let inside = pointer.0 >= place.x
                && pointer.0 <= place.x + place.width
                && pointer.1 >= place.y
                && pointer.1 <= place.y + place.height;
            inside.then_some((pointer.0 - place.x, pointer.1 - place.y))
        });
        match over {
            Some((x, y)) => {
                let index = open.index_at(x, y, now);
                dock.set_drop_index(index);
                open.set_dock_drag(None, Some(index));
                open.dock_drag_over(Some(x), now);
            }
            None => {
                open.set_dock_drag(None, None);
                open.dock_drag_over(None, now);
            }
        }
    }

    /// Runs the menus' roots, and tells the model when one has gone.
    pub fn menus_tick(self: &Rc<Self>, now: Instant) {
        if let Some(interval) = self.playhead_interval()
            && now.duration_since(self.media_read.get()) >= interval
        {
            self.media_read.set(now);
            let positions = self.backend.positions();
            lap("positions");
            if let Some(menus) = self.menus.borrow_mut().as_mut() {
                menus.set_positions(&positions);
            }
            self.dock.borrow_mut().set_positions(&positions);
        }
        let gone = self
            .menus
            .borrow_mut()
            .as_mut()
            .and_then(|menus| menus.tick(now));
        lap("menus-tick");
        if gone == Some(true) {
            self.dock.borrow_mut().menu_closed();
            self.settle(now);
        }
    }

    /// Another plugin's panel opened: the dock's menus, its folder card and its tooltip go (`closeMenus()` of the QML dock, which
    /// the shell called whenever a panel opened).
    pub fn other_panel_opened(self: &Rc<Self>) {
        let now = Instant::now();
        {
            let mut dock = self.dock.borrow_mut();
            dock.dismiss_tooltip(now);
            dock.menu_closed();
            dock.close_folder();
        }
        // Whichever menu is up closes the way Escape closes it: an app menu, a window's or a folder's.
        if let Some(menus) = self.menus.borrow_mut().as_mut() {
            menus.close();
        }
        self.settle(now);
    }

    /// What the rows of the menus asked for is done, on the plugin's own turn.
    pub fn drain_menu_actions(self: &Rc<Self>) {
        let actions = self
            .menus
            .borrow_mut()
            .as_mut()
            .map(Menus::take_actions)
            .unwrap_or_default();
        let now = Instant::now();
        for action in actions {
            self.menu_action(action, now);
        }
        self.settle(now);
    }

    fn menu_action(self: &Rc<Self>, action: MenuAction, now: Instant) {
        match action {
            MenuAction::Pin(group) => self.dock.borrow_mut().menu_pin(&group, now),
            MenuAction::LaunchNew(group) => self.dock.borrow_mut().launch(&group, true, now),
            MenuAction::DesktopAction(group, id) => {
                self.dock.borrow_mut().launch_action(&group, &id);
            }
            MenuAction::ActivateWindow(id) => self.dock.borrow_mut().menu_activate(id),
            MenuAction::CloseWindow(id) => self.dock.borrow_mut().menu_close(id),
            MenuAction::CancelLaunch(group) => {
                self.dock.borrow_mut().cancel_launch(&group);
            }
            MenuAction::OpenFolder(folder, intent) => {
                self.dock.borrow_mut().open_folder(&folder, intent, now);
            }
            MenuAction::Ungroup(folder) => {
                self.dock.borrow_mut().ungroup_folder(&folder, now);
            }
            MenuAction::Window(act) => self.dock.borrow_mut().window_act(act),
            MenuAction::Media(bus, action) => {
                if let bingux_ui::desktop::MediaAction::Scrub(held) = action {
                    if let Some(menus) = self.menus.borrow_mut().as_mut() {
                        menus.set_scrub(held);
                    }
                    return;
                }
                let player = self
                    .dock
                    .borrow()
                    .players
                    .iter()
                    .find(|player| player.id == bus)
                    .cloned();
                if let Some(player) = player {
                    // The bar follows the pointer at once, as the QML's slider does while it is held.
                    if let bingux_ui::desktop::MediaAction::Seek(position) = action
                        && let Some(menus) = self.menus.borrow_mut().as_mut()
                    {
                        menus.set_positions(&[(bus.clone(), position)]);
                    }
                    if let Some(command) = player.command(action) {
                        self.backend.media_command(&bus, command);
                    }
                }
            }
            MenuAction::NoteDismiss(id) => self.backend.dismiss_notification(id),
            MenuAction::NoteInvoke(id, key) => {
                self.backend.invoke_notification(id, &key);
                if key == "default"
                    && let Some(menus) = self.menus.borrow_mut().as_mut()
                {
                    menus.close();
                }
            }
            MenuAction::WindowActions(id, _) => {
                let menu = self.dock.borrow().window_menu(id);
                let flags = self.backend.window_flags(id);
                let workspaces = self.backend.move_targets(id);
                let mut menus = self.menus.borrow_mut();
                if let (Some(menu), Some(menus)) = (menu, menus.as_mut()) {
                    let at = menus.window_point(id);
                    menus.open_window(id, menu.minimised, flags, &workspaces, at, now);
                }
            }
        }
    }

    pub fn dock(&self) -> std::cell::RefMut<'_, Dock> {
        self.dock.borrow_mut()
    }

    pub fn strip(&self) -> State<DockStrip> {
        self.strip
    }

    // ---- what the world tells the dock -------------------------------------------------------------------------------

    pub fn windows_changed(self: &Rc<Self>, windows: Vec<crate::windows::Window>) {
        let now = Instant::now();
        self.dock.borrow_mut().set_windows(windows, now);
        self.changed(now);
    }

    pub fn set_prefs(self: &Rc<Self>, prefs: Prefs) {
        let now = Instant::now();
        self.dock.borrow_mut().set_prefs(prefs, now);
        self.changed(now);
    }

    pub fn set_apps(self: &Rc<Self>, apps: Apps) {
        let now = Instant::now();
        self.dock.borrow_mut().set_apps(apps, now);
        self.changed(now);
    }

    /// The installed Steam games were read.
    pub fn set_games(self: &Rc<Self>, games: Vec<crate::steam::Game>) {
        let now = Instant::now();
        self.dock.borrow_mut().set_games(games, now);
        self.changed(now);
    }

    pub fn set_notifications(self: &Rc<Self>, notifications: Vec<crate::matching::Notification>) {
        let now = Instant::now();
        self.dock.borrow_mut().set_notifications(notifications);
        self.refresh_open_menu();
        self.changed(now);
    }

    /// The media service told of a change: a player came or went, or its track, playback, clock or abilities changed. The
    /// model hears of it; an app menu that is open follows (a player that came or went adds or removes its card).
    pub fn media_changed(self: &Rc<Self>) {
        let players = self.backend.players();
        let same = self
            .dock
            .borrow()
            .players
            .iter()
            .map(|player| &player.id)
            .eq(players.iter().map(|player| &player.id));
        if let Some(menus) = self.menus.borrow_mut().as_mut()
            && menus.shows_media()
        {
            menus.set_media(&players);
        }
        self.dock.borrow_mut().set_players(players);
        if !same {
            self.refresh_open_menu();
        }
    }

    /// The app menu that is open is built again from what the model holds now.
    fn refresh_open_menu(self: &Rc<Self>) {
        let group = self
            .menus
            .borrow()
            .as_ref()
            .and_then(|menus| menus.open_group().map(str::to_owned));
        let Some(group) = group else {
            return;
        };
        let data = self.dock.borrow().app_menu(&group);
        if let (Some(data), Some(menus)) = (data, self.menus.borrow_mut().as_mut()) {
            menus.refresh_app(&data);
        }
    }

    /// How often the playhead of the open player card moves, when it does: every frame, or each second under reduced motion.
    fn playhead_interval(&self) -> Option<Duration> {
        let running = self
            .menus
            .borrow()
            .as_ref()
            .is_some_and(Menus::playhead_running);
        running.then(|| {
            if self.dock.borrow().reduced {
                PLAYHEAD_REDUCED
            } else {
                FRAME
            }
        })
    }

    /// When the playhead next moves.
    fn playhead_due(&self) -> Option<Instant> {
        self.playhead_interval()
            .map(|interval| self.media_read.get() + interval)
    }

    pub fn set_streams(self: &Rc<Self>, streams: Vec<crate::matching::Stream>) {
        let now = Instant::now();
        self.dock.borrow_mut().set_streams(streams);
        self.changed(now);
    }

    /// The first windows, preferences and applications are in: the dock appears.
    pub fn start(self: &Rc<Self>) {
        if self.started.replace(true) {
            return;
        }
        let now = Instant::now();
        self.dock.borrow_mut().show(now);
        self.changed(now);
    }

    // ---- the turn ----------------------------------------------------------------------------------------------------

    /// Hands the output as it is now to everything that holds it: the model, the tooltip, the menus and the folder card. The
    /// host says so when a mode or scale change moves or resizes the output after the dock attached (`output_changed`). The model
    /// lays the dock out in the desktop area the sidebar leaves ([`Insets::area`]); the cards keep to the whole output.
    fn follow_output(&self, info: &OutputInfo, now: Instant) {
        *self.output.borrow_mut() = Some(info.clone());
        let covered = self
            .surfaces
            .borrow()
            .handle
            .as_ref()
            .map(|handle| handle.output_insets(&info.connector))
            .unwrap_or_default();
        let whole = Rect::new(info.x, info.y, info.width, info.height);
        let left = covered.area(whole);
        let area = Place {
            x: left.x,
            y: left.y,
            width: left.width,
            height: left.height,
        };
        if self.dock.borrow().output != area {
            self.dock.borrow_mut().set_output(area, now);
        }
        let whole_place = Place {
            x: whole.x,
            y: whole.y,
            width: whole.width,
            height: whole.height,
        };
        if self.whole.replace(whole_place) == whole_place {
            return;
        }
        if let Some(tooltip) = self.tooltip.borrow().as_ref() {
            tooltip.set_output(whole);
        }
        if let Some(menus) = self.menus.borrow_mut().as_mut() {
            menus.set_output(whole_place);
        }
        if let Some(open) = self.folder.borrow().as_ref() {
            open.set_output(whole, now);
        }
    }

    /// The sidebar covers another part of the output `connector`: the dock is laid out again in what is left.
    fn insets_changed(self: &Rc<Self>, connector: &str) {
        let output = self.output.borrow().clone();
        if let Some(output) = output
            && output.connector == connector
        {
            let now = Instant::now();
            self.follow_output(&output, now);
            self.changed(now);
        }
    }

    /// Runs the model's timers, carries out what it asked for, and puts the surfaces where it now says.
    /// Something outside the shell's own turns changed the model (a notification, a window, a preference, a sound): settle it, and
    /// ask the shell for a turn. A change that moves nothing yet (a badge that starts to fade in is still at 0 on the instant it
    /// starts) leaves the strip equal, so nothing else would wake the shell, and no frame would be asked for to play the rest of
    /// it: the model has a motion due and no turn is there to arm its timer.
    pub fn changed(self: &Rc<Self>, now: Instant) {
        self.settle(now);
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }

    pub fn settle(self: &Rc<Self>, now: Instant) {
        self.last_turn.set(now);
        let (effects, strip) = {
            let mut dock = self.dock.borrow_mut();
            dock.tick(now);
            lap("model");
            (dock.take_effects(), dock.view(now))
        };
        lap("view");
        for effect in effects {
            self.carry_out(effect, now);
        }
        lap("effects");
        let mut state = self.strip;
        if *state.peek() != strip {
            state.set(strip);
        }
        self.sync_surfaces(now);
        self.publish_edge();
        lap("surfaces");
        self.sync_folder(now);
        lap("folder");
        self.sync_drag_icon(now);
        lap("drag");
        self.publish_minimise_targets(now);
    }

    /// Tells each window where its tile is (`minimise_target`), so a window that minimises shrinks toward its item and one that is
    /// restored grows from it. A window is written when its tile moved, and a window whose group has no tile has its target cleared.
    fn publish_minimise_targets(&self, now: Instant) {
        let wanted: std::collections::BTreeMap<u64, [f64; 4]> = self
            .dock
            .borrow()
            .minimise_targets(now)
            .into_iter()
            .map(|(window, rect)| (window.0, rect))
            .collect();
        let mut held = self.targets.borrow_mut();
        for (window, rect) in &wanted {
            if held.get(window) != Some(rect) {
                let _ = self
                    .host
                    .node(gnoblin::tree::NodeId(*window))
                    .set("minimise_target", rect.to_vec());
            }
        }
        for window in held.keys().filter(|window| !wanted.contains_key(window)) {
            let _ = self
                .host
                .node(gnoblin::tree::NodeId(*window))
                .set("minimise_target", Vec::<f64>::new());
        }
        *held = wanted;
    }

    fn carry_out(self: &Rc<Self>, effect: Effect, now: Instant) {
        match effect {
            Effect::Window(act) => self.backend.act(act),
            Effect::Launch {
                group,
                serial,
                desktop_id,
                new_window,
            } => self.backend.launch(&group, serial, &desktop_id, new_window),
            Effect::LaunchAction { desktop_id, action } => {
                self.backend.launch_action(&desktop_id, &action);
            }
            Effect::BeginFeedback { group, desktop_id } => {
                self.backend.begin_feedback(&group, &desktop_id);
            }
            Effect::EndFeedback { group } => self.backend.end_feedback(&group),
            Effect::LaunchGrowth { group } => self.launch_growth(&group, now),
            Effect::Save {
                patch,
                state,
                layout: _,
            } => self.backend.save(patch, state),
            Effect::Notify(notice) => self.backend.notify(&notice),
            Effect::Interacted => self.backend.interacted(),
            Effect::DropOnDesktop { desktop_id, at } => {
                self.backend.drop_on_desktop(&desktop_id, at)
            }
            Effect::Tooltip(card) => self.tooltip_card(card),
            Effect::GrabPointer(grab) => {
                let surfaces = self.surfaces.borrow();
                if let (Some(handle), Some(node)) = (&surfaces.handle, surfaces.node) {
                    if grab {
                        handle.grab_pointer(node);
                    } else {
                        handle.release_pointer();
                    }
                }
            }
            // The menus and the folder card are the plugin's popups.
            Effect::AppMenu { .. }
            | Effect::CloseAppMenu
            | Effect::FolderMenu { .. }
            | Effect::Folder(_) => crate::popups::carry_out(self, effect),
        }
    }

    fn output_rect(&self) -> Rect {
        let output = self.dock.borrow().output;
        Rect::new(output.x, output.y, output.width, output.height)
    }

    fn tooltip_card(self: &Rc<Self>, card: TooltipCard) {
        let Some(handle) = self.surfaces.borrow().handle.clone() else {
            return;
        };
        let tooltip = Rc::clone(
            self.tooltip
                .borrow_mut()
                .get_or_insert_with(|| Tooltip::new(handle, self.output_rect())),
        );
        match card {
            TooltipCard::Show { text, tile } | TooltipCard::Move { text, tile } => {
                let top = self.dock.borrow().surface_rect(Instant::now()).y;
                tooltip.show(&text, tile.centre(), top);
            }
            TooltipCard::Hide => {
                let generation = tooltip.hide();
                let tooltip = Rc::clone(&tooltip);
                let _ = self.host.after(
                    u32::try_from(cards::TOOLTIP_FADE.as_millis()).unwrap_or(160) + 20,
                    move |_| tooltip.close(generation),
                );
            }
        }
    }

    fn launch_growth(&self, group: &str, now: Instant) {
        let Some(handle) = self.surfaces.borrow().handle.clone() else {
            return;
        };
        let dock = self.dock.borrow();
        let (Some(place), Some(group)) = (dock.tile_place(group, now), dock.group(group)) else {
            return;
        };
        let icon = dock.icon_size();
        let name = dock.icon_name(group);
        let margin = (place.width - icon) / 2.0;
        cards::launch_growth(
            &handle,
            &self.host,
            &name,
            place.centre(),
            place.y + margin + icon,
            icon,
        );
    }

    fn sync_drag_icon(&self, now: Instant) {
        let Some(handle) = self.surfaces.borrow().handle.clone() else {
            return;
        };
        let icon = self.dock.borrow().drag_icon(now);
        let card = Rc::clone(
            self.drag_icon
                .borrow_mut()
                .get_or_insert_with(|| DragIcon::new(handle)),
        );
        match icon {
            Some(icon) => card.show(&icon.icon, icon.at, icon.size, icon.opacity),
            None => card.hide(),
        }
    }

    /// Puts the three surfaces where the model says: the dock as wide as its tiles, the gap under it, the zone as high as the
    /// window the QML's layer was.
    fn sync_surfaces(&self, now: Instant) {
        let (rect, metrics, output, visible, enabled) = {
            let dock = self.dock.borrow();
            (
                dock.surface_rect(now),
                dock.metrics(),
                dock.output,
                dock.visible(),
                dock.prefs().enabled,
            )
        };
        let mut surfaces = self.surfaces.borrow_mut();
        let Some(handle) = surfaces.handle.clone() else {
            return;
        };
        let width = if visible {
            rect.width.round().max(1.0) as u32
        } else {
            1
        };
        let left = (rect.x - output.x).round().max(0.0) as u32;
        let bottom = (output.y + output.height - (rect.y + rect.height))
            .round()
            .max(0.0) as u32;
        let applied = Applied {
            width,
            height: rect.height.round() as u32,
            left,
            bottom,
            zone: metrics.window_height().round() as u32,
        };
        let zone_changed = applied.zone != surfaces.applied.zone;
        if applied != surfaces.applied {
            let size = Size {
                width,
                height: applied.height,
            };
            if let Some(pill) = surfaces.pill {
                handle.set_surface(
                    pill,
                    Some(size),
                    Some(Margin {
                        left,
                        bottom,
                        ..Margin::default()
                    }),
                );
            }
            if let Some(gap) = surfaces.gap {
                handle.set_surface(
                    gap,
                    Some(Size {
                        width,
                        height: bottom,
                    }),
                    Some(Margin {
                        left,
                        ..Margin::default()
                    }),
                );
            }
            if let Some(zone) = surfaces.zone
                && applied.zone != surfaces.applied.zone
            {
                handle.set_surface(
                    zone,
                    Some(Size {
                        width: 0,
                        height: applied.zone,
                    }),
                    None,
                );
            }
            surfaces.applied = applied;
        }
        if surfaces.shown != visible
            && let Some(node) = surfaces.node
        {
            handle.set_number(node, "opacity", if visible { 1.0 } else { 0.0 });
            surfaces.shown = visible;
        }
        // `desktop.dock` off unmaps the QML's layer: nothing of the dock is drawn, hit or reserved. The three surfaces go and come
        // back together, and the zone's room goes to 0 while they are away.
        if surfaces.enabled != enabled {
            for surface in [surfaces.pill, surfaces.gap, surfaces.zone]
                .into_iter()
                .flatten()
            {
                handle.set_surface_visible(surface, enabled);
            }
            surfaces.enabled = enabled;
        }
        if let Some(zone) = surfaces.zone
            && (surfaces.reserved != enabled || (!enabled && zone_changed))
        {
            handle.set_reserved(zone, if enabled { None } else { Some(0) });
            surfaces.reserved = enabled;
        }
    }

    /// Tells the plugins that keep clear of the dock where its top edge is (`Dock.qml:446`, `dockTopFromBottom`): the surface's
    /// height and the room under it, which follow the icon size, and whether the dock is shown. The slide-in is not in it: the
    /// edge is the settled one, so a card placed while the dock enters does not follow the slide.
    fn publish_edge(&self) {
        let edge = {
            let dock = self.dock.borrow();
            let metrics = dock.metrics();
            DockEdge {
                output: self
                    .output
                    .borrow()
                    .as_ref()
                    .map(|output| output.connector.clone())
                    .unwrap_or_default(),
                top: metrics.bottom_gap() + metrics.surface_height(),
                visible: dock.prefs().enabled && self.started.get(),
            }
        };
        let mut published = self.edge.borrow_mut();
        match published.as_ref() {
            Some(publisher) => publisher.set(edge),
            None if self.edge_refused.get() => {}
            None => match Publisher::start(&self.host, edge) {
                Ok(publisher) => *published = Some(publisher),
                Err(error) => {
                    self.edge_refused.set(true);
                    self.host.say(
                        LogLevel::Warn,
                        &format!("dock: the edge of the dock cannot be published: {error}"),
                    );
                }
            },
        }
    }

    /// Puts the dock's surfaces on `shell`.
    pub fn install<S: bingux_shell_host::Stage>(self: &Rc<Self>, shell: &mut Shell<S>) {
        let metrics = self.dock.borrow().metrics();
        let bottom = Anchor {
            top: false,
            right: false,
            bottom: true,
            left: true,
        };
        let mut pill = SurfaceSpec::new(
            "bingux-dock",
            Band::Top,
            bottom,
            Size {
                width: 1,
                height: metrics.surface_height() as u32,
            },
        );
        pill.margin = Margin {
            bottom: metrics.bottom_gap() as u32,
            ..Margin::default()
        };
        pill.outputs = Outputs::Primary;
        // Centred in the desktop area a sidebar leaves.
        pill.inset = true;
        let plugin = Rc::clone(self);
        let pill_id = shell.add_surface(
            pill,
            Box::new(move |attach: &Attach| -> Box<dyn Content> {
                plugin.attached(attach);
                Box::new(LazyDock::new(Rc::clone(&plugin), attach.clone()))
            }),
        );
        let mut gap = SurfaceSpec::new(
            "bingux-dock gap",
            Band::Top,
            bottom,
            Size {
                width: 1,
                height: metrics.bottom_gap() as u32,
            },
        );
        gap.draws = false;
        gap.outputs = Outputs::Primary;
        gap.inset = true;
        let plugin = Rc::clone(self);
        let gap_id = shell.add_surface(
            gap,
            Box::new(move |_: &Attach| -> Box<dyn Content> {
                Box::new(GapContent {
                    plugin: Rc::clone(&plugin),
                })
            }),
        );
        let mut zone = SurfaceSpec::new(
            "bingux-dock zone",
            Band::Top,
            Anchor {
                top: false,
                right: true,
                bottom: true,
                left: true,
            },
            Size {
                width: 0,
                height: metrics.window_height() as u32,
            },
        );
        zone.draws = false;
        zone.input = false;
        zone.exclusive = Some(Edge::Bottom);
        zone.outputs = Outputs::Primary;
        let zone_id = shell.add_surface(
            zone,
            Box::new(|_: &Attach| -> Box<dyn Content> { Box::new(Nothing) }),
        );
        {
            let mut surfaces = self.surfaces.borrow_mut();
            surfaces.pill = Some(pill_id);
            surfaces.gap = Some(gap_id);
            surfaces.zone = Some(zone_id);
        }
        if self.dock.borrow().prefs().enabled
            && let Some(ready) = &self.ready
        {
            ready.launched(&[ROLE]);
        }
    }

    /// What the renderer draws: the palette the strip is in and whether motion plays.
    fn renderer_known(&self, caps: &Caps) {
        self.caps.set(*caps);
        let mut flat = self.flat;
        if *flat.peek() == caps.program {
            flat.set(!caps.program);
        }
        self.dock.borrow_mut().set_icon_effects(caps.program);
        self.dock
            .borrow_mut()
            .set_reduced_motion(!caps.program || caps.reduced_motion);
    }

    /// The pill's node exists on its output.
    fn attached(&self, attach: &Attach) {
        {
            let mut surfaces = self.surfaces.borrow_mut();
            surfaces.handle = Some(attach.handle.clone());
            surfaces.node = Some(attach.node);
        }
        {
            let mut menus = self.menus.borrow_mut();
            if menus.is_none() {
                *menus = Some(Menus::new(attach, self.waker.borrow().clone()));
            }
        }
        self.follow_output(&attach.output, Instant::now());
    }

    /// The pill's picture is the dock's own: the session manager may reveal the desktop for it.
    fn mapped(&self, attach: &Attach) {
        if let Some(ready) = &self.ready {
            ready.surface(&attach.output.connector, ROLE, true);
        }
    }

    fn input(self: &Rc<Self>, input: &Input, dy: f64) {
        let now = Instant::now();
        {
            let mut dock = self.dock.borrow_mut();
            match input {
                Input::PointerEnter { x, y } => dock.pointer_enter(*x, *y + dy, now),
                Input::PointerLeave => dock.pointer_leave(now),
                Input::PointerMove { x, y } => dock.pointer_move(*x, *y + dy, now),
                Input::PointerButton {
                    x,
                    y,
                    button,
                    pressed,
                } => {
                    let button = match button {
                        Button::Left => DockButton::Left,
                        Button::Right => DockButton::Right,
                        Button::Middle => DockButton::Middle,
                        Button::Other(_) => return,
                    };
                    dock.pointer_button(*x, *y + dy, button, *pressed, now);
                }
                Input::Scroll { x, y, dx, dy: dyy } => dock.wheel(*x, *y + dy, *dx, *dyy, now),
                _ => {}
            }
        }
        self.settle(now);
    }

    /// When the model next has something to do. A motion paints at most 60 times a second: a wake that is already due waits for
    /// 16 ms after the last turn, which keeps it due from then on (a wake that is always "16 ms from now" never comes).
    fn next_frame_due(&self) -> Option<Instant> {
        let now = Instant::now();
        let wake = self.dock.borrow().next_wake(now)?;
        Some(wake.max(self.last_turn.get() + FRAME))
    }
}

/// The tokens the dock's own cards are worked out in: the desktop's scheme and accent as `appearance` has them, in the palette the
/// renderer with `caps` allows (the flat one when it cannot blur).
pub fn tokens_of(appearance: &Appearance, caps: &Caps) -> Tokens {
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    if caps.program {
        tokens
    } else {
        tokens.flat_desktop()
    }
}

/// The look of the dock's node: its radius, two outlines and the blur behind it, from [`DockChrome`] (the fill is in the picture,
/// [`filled_dock_strip`]), in the scheme and accent
/// of `appearance`. The dock's content keeps the node in it as the appearance changes ([`EmbedContent::follow_look`]).
pub fn dock_look(appearance: &Appearance, caps: &Caps) -> Look {
    let chrome = DockChrome::of(&tokens_of(appearance, caps));
    let colour = |bytes: [u8; 4]| Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3]);
    Look {
        radius: f64::from(chrome.radius),
        background: None,
        shadows: Vec::new(),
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
        blur: chrome.blur.then(Blur::default),
    }
}

/// The content of the dock's node: the strip of tiles.
struct DockContent {
    plugin: Rc<Plugin>,
    inner: EmbedContent,
}

impl DockContent {
    fn new(plugin: Rc<Plugin>) -> Self {
        let state = plugin.strip;
        let flat = plugin.flat;
        let mut inner = EmbedContent::new(
            move || {
                let strip = filled_dock_strip(dock_strip(state.read().clone()));
                if *flat.read() {
                    flat_desktop_scope(strip).into_element()
                } else {
                    desktop_scope(strip).into_element()
                }
            },
            (1.0, 88.0),
            1.0,
            Appearance::default(),
        );
        inner.follow_look(dock_look);
        Self { plugin, inner }
    }
}

impl Content for DockContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.plugin.renderer_known(caps);
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        if matches!(input, Input::Key { .. })
            && let Some(menus) = self.plugin.menus.borrow_mut().as_mut()
            && menus.takes_keys()
        {
            menus.key(input);
            return;
        }
        self.plugin.input(input, 0.0);
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        laps_begin();
        self.plugin.menus_tick(now);
        lap("menus");
        self.plugin.settle(now);
        lap("settle");
        self.inner.tick(now);
        lap("inner");
        laps_log(&self.plugin.host, "tick");
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let model = self.plugin.next_frame_due();
        let menus = self
            .plugin
            .menus
            .borrow()
            .as_ref()
            .and_then(Menus::next_frame_due);
        let playhead = self.plugin.playhead_due();
        [model, self.inner.next_frame_due(), menus, playhead]
            .into_iter()
            .flatten()
            .min()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        Cursor::Default
    }

    fn label(&self) -> String {
        "Dock".to_owned()
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        self.plugin.follow_output(output, Instant::now());
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        if let Some(menus) = self.plugin.menus.borrow_mut().as_mut() {
            menus.set_waker(waker.clone());
        }
        *self.plugin.waker.borrow_mut() = Some(waker.clone());
        self.inner.set_waker(waker);
    }
}

/// The pill's content, made once the process's fonts are ready.
///
/// The first root a process makes builds its fonts and asks fontconfig, which took 0.85 s of the plugin thread inside the plugin's
/// entry, over the turn's 5 ms (`design/shell.md`, "Native plugins"); a root made after the warm-up thread has finished
/// ([`bingux_ui::embed::prepare_thread`]) takes a few milliseconds. The pill is shown blank until then and asks for a turn every
/// [`FONTS_POLL`]; the model hears of the renderer and the output at once, so nothing the dock decides waits for the picture.
struct LazyDock {
    plugin: Rc<Plugin>,
    attach: Attach,
    inner: Option<DockContent>,
    size: Option<(f64, f64, f64, Caps)>,
    waker: Option<Waker>,
    /// When the fonts are next looked for.
    retry: Instant,
}

/// How often a pill without its content looks for the fonts.
const FONTS_POLL: Duration = Duration::from_millis(10);

impl LazyDock {
    fn new(plugin: Rc<Plugin>, attach: Attach) -> Self {
        Self {
            plugin,
            attach,
            inner: None,
            size: None,
            waker: None,
            retry: Instant::now(),
        }
    }

    /// Makes the content when the fonts are ready and gives it everything it was told while it was not there.
    fn build(&mut self, now: Instant) {
        if self.inner.is_some() || now < self.retry {
            return;
        }
        if !bingux_ui::embed::prepare_thread() {
            self.retry = now + FONTS_POLL;
            return;
        }
        let mut content = DockContent::new(Rc::clone(&self.plugin));
        content.inner.attached(&self.attach);
        if let Some(waker) = self.waker.clone() {
            content.inner.set_waker(waker);
        }
        if let Some((width, height, scale, caps)) = &self.size {
            content.inner.resize(*width, *height, *scale, caps);
        }
        self.plugin.mapped(&self.attach);
        self.inner = Some(content);
    }
}

impl Content for LazyDock {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.plugin.renderer_known(caps);
        self.size = Some((width, height, scale, *caps));
        if let Some(inner) = self.inner.as_mut() {
            inner.inner.resize(width, height, scale, caps);
        }
    }

    fn input(&mut self, input: &Input) {
        if let Some(inner) = self.inner.as_mut() {
            inner.input(input);
        }
    }

    fn tick(&mut self, now: Instant) {
        self.build(now);
        if let Some(inner) = self.inner.as_mut() {
            inner.tick(now);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        match &self.inner {
            Some(inner) => inner.next_frame_due(),
            None => Some(self.retry),
        }
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        match self.inner.as_mut() {
            Some(inner) => inner.render(frame),
            None => Damage::none(),
        }
    }

    fn cursor(&self) -> Cursor {
        Cursor::Default
    }

    fn label(&self) -> String {
        "Dock".to_owned()
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        self.plugin.follow_output(output, Instant::now());
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        if let Some(inner) = self.inner.as_mut() {
            inner.motion_ended(property, completed);
        }
    }

    fn set_waker(&mut self, waker: Waker) {
        if let Some(menus) = self.plugin.menus.borrow_mut().as_mut() {
            menus.set_waker(waker.clone());
        }
        *self.plugin.waker.borrow_mut() = Some(waker.clone());
        match self.inner.as_mut() {
            Some(inner) => inner.inner.set_waker(waker),
            None => self.waker = Some(waker),
        }
    }
}

/// The strip under the dock down to the output's edge: it takes the input and gives it to the dock, `dy` below its top.
struct GapContent {
    plugin: Rc<Plugin>,
}

impl Content for GapContent {
    fn resize(&mut self, _: f64, _: f64, _: f64, _: &Caps) {}

    fn input(&mut self, input: &Input) {
        let dy = self.plugin.dock.borrow().metrics().surface_height();
        self.plugin.input(input, dy);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, _: &mut Frame) -> Damage {
        Damage::none()
    }
}

/// A surface that draws nothing and hears nothing.
struct Nothing;

impl Content for Nothing {
    fn resize(&mut self, _: f64, _: f64, _: f64, _: &Caps) {}

    fn input(&mut self, _: &Input) {}

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, _: &mut Frame) -> Damage {
        Damage::none()
    }
}

/// Reads `bingux.toml`'s dock preferences and the dock's own state file.
fn read_prefs() -> Result<Prefs, String> {
    bingux_config::load()
        .map(|loaded| {
            Prefs::from_desktop(&loaded.config.desktop)
                .with_state(crate::state::DockState::read(), &|id| {
                    id.trim_end_matches(".desktop").to_owned()
                })
        })
        .map_err(|error| error.to_string())
}

fn stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The directories applications are installed in, which change when one is.
fn application_stamp(dirs: &Dirs) -> Vec<Option<std::time::SystemTime>> {
    std::iter::once(&dirs.data_home)
        .chain(&dirs.data_dirs)
        .map(|dir| {
            std::fs::metadata(dir.join("applications"))
                .and_then(|meta| meta.modified())
                .ok()
        })
        .collect()
}

/// The threads the dock starts, which end with its generation.
type Workers = Vec<Worker>;

/// Starts the threads that read what the dock waits on: the preferences' changes and the installed applications, each a
/// [`Worker`], and the sound ([`Sound`], which also owns the audio meter's thread when this plugin owns the meter). The caller keeps
/// them until the generation retires.
fn start_workers(host: &Host) -> (Workers, Sound) {
    let mut workers = Workers::new();
    let poster = host.poster();
    let preferences_poster = poster;
    match Worker::spawn(
        "dock-preferences",
        || {},
        move |stop| {
            let poster = preferences_poster;
            let files = [
                bingux_config::config_path(),
                crate::state::path().unwrap_or_default(),
            ];
            let mut seen = files.clone().map(|file| stamp(&file));
            // Looks when the plugin says the config may have changed, and every few seconds for the dock's own file, which no
            // signal tells of.
            while stop.wait(POLL) != Woken::Stopped {
                let now = files.clone().map(|file| stamp(&file));
                if now == seen {
                    continue;
                }
                seen = now;
                match read_prefs() {
                    Ok(prefs) => {
                        let _ = poster.post(move |_| {
                            if let Some(plugin) = active() {
                                plugin.set_prefs(prefs);
                            }
                        });
                    }
                    Err(error) => poster.log_at(
                        LogLevel::Warn,
                        &format!("dock: the preferences could not be read: {error}"),
                    ),
                }
            }
        },
    ) {
        Ok(worker) => {
            let nudged = Arc::clone(worker.stop());
            if let Err(error) = bingux_shell_host::follow::on_touched(host, move || nudged.nudge())
            {
                host.say(
                    LogLevel::Warn,
                    &format!("dock: the config's changes are not heard: {error}"),
                );
            }
            workers.push(worker);
        }
        Err(error) => host.say(
            LogLevel::Warn,
            &format!("dock: the preferences cannot be watched: {error}"),
        ),
    }
    let applications_poster = poster;
    match Worker::spawn(
        "dock-applications",
        || {},
        move |stop| {
            let poster = applications_poster;
            let dirs = Dirs::from_env();
            let mut seen: Option<Vec<Option<std::time::SystemTime>>> = None;
            loop {
                let now = application_stamp(&dirs);
                if seen.as_ref() != Some(&now) {
                    seen = Some(now);
                    let entries = apps::scan(&dirs);
                    let _ = poster.post(move |_| {
                        if let Some(plugin) = active() {
                            plugin.set_apps(Apps::new(&entries));
                            plugin.start();
                        }
                    });
                }
                if stop.sleep(POLL_APPS) {
                    break;
                }
            }
        },
    ) {
        Ok(worker) => workers.push(worker),
        Err(error) => host.say(
            LogLevel::Warn,
            &format!("dock: the applications cannot be watched: {error}"),
        ),
    }
    // The installed Steam games (`steam-games.py`): read here, off the plugin thread, at start, every five minutes and when the
    // applications change, and handed to the dock only when they differ from what it has.
    let steam_poster = poster;
    match Worker::spawn(
        "dock-steam",
        || {},
        move |stop| {
            let poster = steam_poster;
            let dirs = Dirs::from_env();
            let steam = crate::steam::Dirs::from_env();
            let mut stamp_seen: Option<Vec<Option<std::time::SystemTime>>> = None;
            let mut read_at: Option<Instant> = None;
            let mut told: Option<Vec<crate::steam::Game>> = None;
            loop {
                let stamp = application_stamp(&dirs);
                let due = read_at.is_none_or(|at| at.elapsed() >= STEAM_EVERY);
                if due || stamp_seen.as_ref() != Some(&stamp) {
                    stamp_seen = Some(stamp);
                    read_at = Some(Instant::now());
                    let games = crate::steam::installed_games(&steam);
                    if told.as_ref() != Some(&games) {
                        told = Some(games.clone());
                        let _ = poster.post(move |_| {
                            if let Some(plugin) = active() {
                                plugin.set_games(games);
                            }
                        });
                    }
                }
                if stop.sleep(POLL_APPS) {
                    break;
                }
            }
        },
    ) {
        Ok(worker) => workers.push(worker),
        Err(error) => host.say(
            LogLevel::Warn,
            &format!("dock: the Steam games cannot be read: {error}"),
        ),
    }
    // The notifications plugin's per-app export: asked for now and again on each change it tells. A session without that
    // plugin has no export and no badges.
    {
        bingux_shell_host::notifications::follow(host, "dock", move |text| {
            let notifications = crate::feeds::parse_apps(text);
            let _ = poster.post(move |_| {
                if let Some(plugin) = active() {
                    plugin.set_notifications(notifications);
                }
            });
        });
    }
    // The sound: the audio meter's lists, from the plugin that owns the meter (this one, when no other does).
    let sound = Sound::start(host, |streams| {
        if let Some(plugin) = active() {
            plugin.set_streams(streams);
        }
    });
    (workers, sound)
}

/// Subscribes to the compositor's windows: each change reads them all again, which is cheap and cannot drift.
fn watch_windows(host: &Host, live: &Rc<Live>) {
    let again = {
        let live = Rc::clone(live);
        move || {
            if let Some(plugin) = active() {
                plugin.windows_changed(live.windows());
            }
        }
    };
    let subscriptions = [
        host.on_client_created({
            let again = again.clone();
            move |_, _| again()
        }),
        host.on_client_destroyed({
            let again = again.clone();
            move |_, _| again()
        }),
        host.on_title_changed({
            let again = again.clone();
            move |_, _, _| again()
        }),
        host.on_app_id_changed({
            let again = again.clone();
            move |_, _, _| again()
        }),
    ];
    for subscription in subscriptions {
        match subscription {
            Ok(subscription) => std::mem::forget(subscription),
            Err(error) => host.say(
                LogLevel::Warn,
                &format!("dock: the windows could not be watched: {error}"),
            ),
        }
    }
    for property in ["focused", "minimised", "minimising", "parent_window"] {
        let again = again.clone();
        match host.on_window_property_changed(property, move |_, _, _| again()) {
            Ok(subscription) => std::mem::forget(subscription),
            Err(error) => host.say(
                LogLevel::Warn,
                &format!("dock: {property} could not be watched: {error}"),
            ),
        }
    }
}

/// Where the CPU time of the plugin's entry went, in its own steps: the entry is a turn of the plugin thread with the turn's budget
/// (`design/shell.md`, "Native plugins"), and the first turns' laps reset the dock's tick laps, so it keeps its own.
struct EntrySteps {
    last: Duration,
    steps: Vec<(&'static str, u128)>,
}

impl EntrySteps {
    fn begin() -> Self {
        Self {
            last: bingux_shell_host::timing::thread_cpu(),
            steps: Vec::new(),
        }
    }

    fn lap(&mut self, what: &'static str) {
        let now = bingux_shell_host::timing::thread_cpu();
        self.steps
            .push((what, now.saturating_sub(self.last).as_micros()));
        self.last = now;
    }

    /// Logs the steps when the entry took [`LAPS_FLOOR`] of CPU time or more.
    fn log(&self, host: &Host) {
        let total: u128 = self.steps.iter().map(|(_, spent)| spent).sum();
        if total < LAPS_FLOOR.as_micros() {
            return;
        }
        let parts: Vec<String> = self
            .steps
            .iter()
            .filter(|(_, spent)| *spent >= 100)
            .map(|(name, spent)| format!("{name}={spent}"))
            .collect();
        host.say(
            LogLevel::Info,
            &format!("dock-laps entry {}", parts.join(" ")),
        );
    }
}

/// A text of a call's arguments (see `bingux_shell_host::args`): an app named by digits is still a name.
fn arg_text(args: &[gnoblin::services::Val], at: usize) -> String {
    bingux_shell_host::args::text_or_empty(args, at)
}

/// Runs one operation of [`crate::control`] on the live dock and answers its JSON: the operation's own, or
/// `{"ok":false,"error":...}`. The dock then settles, so what the operation asked for is carried out in this call.
fn control(
    run: impl FnOnce(&mut Dock, Instant) -> Result<serde_json::Value, String>,
) -> gnoblin::Result<gnoblin::services::Val> {
    let answer = match active() {
        None => serde_json::json!({ "ok": false, "error": "The dock is not running" }),
        Some(plugin) => {
            let now = Instant::now();
            let result = run(&mut plugin.dock(), now);
            plugin.changed(now);
            result.unwrap_or_else(|error| serde_json::json!({ "ok": false, "error": error }))
        }
    };
    Ok(gnoblin::services::Val::Text(answer.to_string()))
}

/// The exports `binguxctl dock` and `binguxctl apps launch` call: `dock::list`, `dock::pin ID`, `dock::unpin ID`,
/// `dock::move ID POSITION`, `dock::launch ID`, `dock::activate ID` and `dock::launch_app DESKTOP_ID NEW_WINDOW`.
fn export_control(host: &Host) -> gnoblin::Result<()> {
    use gnoblin::services::Val;
    host.export("dock::list", |_| match active() {
        Some(plugin) => Ok(Val::Text(plugin.dock().control_list().to_string())),
        None => control(|_, _| Err("The dock is not running".to_owned())),
    })?;
    host.export("dock::pin", |args| {
        let id = arg_text(args, 0);
        control(|dock, now| dock.control_pin(&id, true, now))
    })?;
    host.export("dock::unpin", |args| {
        let id = arg_text(args, 0);
        control(|dock, now| dock.control_pin(&id, false, now))
    })?;
    host.export("dock::move", |args| {
        let id = arg_text(args, 0);
        let position = arg_text(args, 1).parse::<usize>();
        control(|dock, now| match position {
            Ok(position) => dock.control_move(&id, position, now),
            Err(_) => Err("Invalid dock position".to_owned()),
        })
    })?;
    host.export("dock::launch", |args| {
        let id = arg_text(args, 0);
        control(|dock, now| dock.control_launch(&id, now))
    })?;
    host.export("dock::activate", |args| {
        let id = arg_text(args, 0);
        control(|dock, now| dock.control_activate(&id, now))
    })?;
    host.export("dock::launch_app", |args| {
        let id = arg_text(args, 0);
        let new_window = arg_text(args, 1) == "true";
        control(|dock, now| dock.control_launch_app(&id, new_window, now))
    })?;
    host.export("dock::windows", |_| match active() {
        Some(plugin) => Ok(Val::Text(plugin.dock().control_windows().to_string())),
        None => control(|_, _| Err("The dock is not running".to_owned())),
    })?;
    host.export("dock::layout", |_| match active() {
        Some(plugin) => Ok(Val::Text(plugin.dock().control_layout().to_string())),
        None => control(|_, _| Err("The dock is not running".to_owned())),
    })?;
    Ok(())
}

/// The plugin: reads what it needs, installs the surfaces and runs the shell until the generation retires.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    // Before the sound meter is started (`start_workers`, ahead of the shell's own start): the program is found under the prefix the
    // block names, and the prefix is read here.
    bingux_shell_host::install::init(g);
    let host = g.host().clone();
    let mut steps = EntrySteps::begin();
    let prefs = match read_prefs() {
        Ok(prefs) => prefs,
        Err(error) => {
            host.say(
                LogLevel::Warn,
                &format!("dock: the preferences could not be read: {error}"),
            );
            Prefs::default()
        }
    };
    if !prefs.enabled {
        host.say(
            LogLevel::Info,
            "dock: desktop.dock is off; the dock is hidden until it is turned on",
        );
    }
    steps.lap("prefs");
    let live = Rc::new(Live::new(g));
    steps.lap("live");
    let plugin = Plugin::new(&host, live.clone(), prefs, Ready::from_env(&host, ROLE));
    steps.lap("plugin");
    ACTIVE.with(|active| *active.borrow_mut() = Some(Rc::clone(&plugin)));
    // The edge is answered from the start (hidden until the first data is in), so a reader never takes the dock for absent.
    plugin.publish_edge();
    plugin.dock().set_windows(live.windows(), Instant::now());
    steps.lap("windows");
    watch_windows(&host, &live);
    steps.lap("watch-windows");
    if let Err(error) = live.watch_media(|| {
        if let Some(plugin) = active() {
            plugin.media_changed();
        }
    }) {
        host.say(
            LogLevel::Warn,
            &format!("dock: the media players could not be watched: {error}"),
        );
    }
    // The players as they are now: the model keeps them from here on (`media_changed`), so a menu opening reads nothing.
    plugin.media_changed();
    steps.lap("watch-media");
    let (workers, sound) = start_workers(&host);
    steps.lap("workers");
    bingux_shell_host::on_shutdown(move || {
        // The edge goes first: the readers are told the dock is gone while its plugin still stands.
        if let Some(plugin) = active() {
            plugin.edge.borrow_mut().take();
        }
        ACTIVE.with(|active| *active.borrow_mut() = None);
        // The meter ends first, if this plugin owns it, and the plugin that reads from it is told.
        drop(sound);
        drop(workers);
    });
    panels::listen(
        &host,
        "dock",
        // The dock opens no panel the others close for: a press on it tells search through `bingux.dock.interacted`.
        |_| false,
        |_| {
            if let Some(plugin) = active() {
                plugin.other_panel_opened();
            }
        },
    );
    steps.lap("panels");
    export_control(&host)?;
    steps.lap("exports");
    let installed = Rc::clone(&plugin);
    let followed = g.clone();
    let started = bingux_shell_host::start(g, move |shell| {
        installed.install(shell);
        let plugin = Rc::clone(&installed);
        if let Err(error) =
            bingux_shell_host::inset::follow(&followed, shell.handle(), move |connector, _| {
                plugin.insets_changed(connector);
            })
        {
            followed.host().say(
                LogLevel::Warn,
                &format!("dock: the sidebar's insets are not followed: {error}"),
            );
        }
    });
    steps.lap("start");
    steps.log(&host);
    started
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process. It is a turn of the
/// plugin thread like any other, so it is held to the turn's budget (`design/shell.md`, "Native plugins").
#[gnoblin::main]
fn entry(g: &Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_host::timed_entry(g, "dock", || run(g))
}
