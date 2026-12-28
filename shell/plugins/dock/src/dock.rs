//! The dock's model: what is on it, what it asks of the windows and the preferences, and the frame it draws at a moment.
//!
//! [`Dock`] is the whole of `Dock.qml` that is not drawing: the groups, the windows and their history, the launches, the layout and
//! the folders, the tiles' motion, the pointer and the drag. It reads a clock it is given and returns [`Effect`]s; the plugin
//! around it reads the compositor and the disk into it and carries the effects out. [`pointer`](crate::pointer) holds its input
//! half.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use bingux_shell_host::Curve;

use crate::apps::{Apps, Entry};
use crate::config::{Click, Middle, Prefs};
use crate::effects::{Effect, Place, TooltipCard};
use crate::folders::{self, Layout};
use crate::groups::{EXIT_LIMIT, Group, Grouper, Inputs, Presence};
use crate::indicators::Indicators;
use crate::launch::{self, Launches, Reporter};
use crate::layout::{self, Metrics, Row};
use crate::matching::{self, Card, Notification, Stream};
use crate::media::Player;
use crate::motion::{Animated, sooner};
use crate::pointer::{Drag, FolderDock, Hold, Pointer};
use crate::tips::{self, Tips};
use crate::windows::{Act, Tracker, Window, WindowId};
use bingux_ui::desktop::{
    AppBody, Badges, Body, DockStrip, FolderBody, Mini, Plate, Tile as TileView,
};

/// How many notification cards an app's menu lists, newest first.
pub const CARDS: usize = 5;
/// `Theme.motion`: the short motion of a state change.
const MOTION_MS: u64 = 120;
/// A tile coming in or going out takes three of them.
const PRESENCE_MS: u64 = MOTION_MS * 3;
/// How long the dock slides in when it is first shown.
const ENTER_MS: u64 = 360;
/// A tile that makes room for a dragged one, and the dragged tile's lift.
const REORDER_MS: u64 = 180;
/// How long the audio badge stays after the sound stops.
const AUDIO_FADE_MS: u64 = 2000;
/// The refresh waits this long for the compositor's updates to settle (`refreshDebounce`).
const DEBOUNCE: Duration = Duration::from_millis(16);
/// A menu is made ready this long before it opens (`menuPrepare`).
pub(crate) const MENU_PREPARE: Duration = Duration::from_millis(32);
/// The order the tiles show is kept in the state file this long after the dock first shows (`orderCache`).
const OBSERVE_AFTER: Duration = Duration::from_millis(500);

/// One tile's motion.
#[derive(Clone, Debug)]
pub(crate) struct Tile {
    /// How far the tile has come in, 0 to 1: its slot's width, its opacity and its slide follow.
    pub progress: Animated,
    /// Which way the icon slides while the tile comes or goes: toward the middle of the dock.
    pub slide: f64,
    pub scale: Animated,
    pub opacity: Animated,
    /// Room made for a dragged tile.
    pub shift: Animated,
    pub indicators: Indicators,
    pub notifications: Animated,
    pub audio: Animated,
    pub failure: Animated,
    pub pin: Animated,
    /// The pointer cannot use a tile that is coming in.
    pub entering: bool,
}

impl Tile {
    fn new(now: Instant, reduced: bool) -> Self {
        Self {
            progress: Animated::at(1.0, now),
            slide: 1.0,
            scale: Animated::at(1.0, now),
            opacity: Animated::at(1.0, now),
            shift: Animated::at(0.0, now),
            indicators: Indicators::new(now, reduced),
            notifications: Animated::at(0.0, now),
            audio: Animated::at(0.0, now),
            failure: Animated::at(0.0, now),
            pin: Animated::at(0.0, now),
            entering: false,
        }
    }
}

/// The dock.
pub struct Dock {
    pub(crate) prefs: Prefs,
    pub(crate) apps: Apps,
    pub(crate) tracker: Tracker,
    pub(crate) grouper: Grouper,
    pub(crate) launches: Launches,
    pub(crate) tiles: BTreeMap<String, Tile>,
    /// The output the dock is on, in global logical pixels.
    pub(crate) output: Place,
    /// The icon size now: the preference, less what the row needs to fit.
    pub(crate) icon: f64,
    pub(crate) reduced: bool,
    /// Whether the renderer draws what the QML's layers did (`!Theme.softwareRendering`): an icon's drop shadow, the clear ring
    /// round a badge and the grey of a failed launch.
    pub(crate) icon_effects: bool,
    /// Whether the dock has been shown. Nothing enters before, and the saved order is not disturbed.
    pub(crate) ready: bool,
    /// How far below its place the surface is while it slides in.
    pub(crate) rise: Animated,
    pub(crate) associations: BTreeMap<WindowId, String>,
    /// The group a launch is waiting for a window of, and until when.
    pub(crate) pending: Option<(String, Instant)>,
    pub(crate) notifications: Vec<Notification>,
    /// The media players of the session, as the app menu last read them.
    pub(crate) players: Vec<Player>,
    pub(crate) streams: Vec<Stream>,
    pub(crate) pointer: Pointer,
    pub(crate) hold: Hold,
    pub(crate) drag: Drag,
    pub(crate) tips: Tips,
    /// The tile whose menu is open, or is being made ready.
    pub(crate) menu: Option<(String, Option<Instant>)>,
    pub(crate) folder: FolderDock,
    /// How far the row is scrolled when it is wider than the surface.
    pub(crate) scroll: f64,
    pub(crate) last_wheel: Option<Instant>,
    pub(crate) effects: Vec<Effect>,
    pub(crate) refresh_due: Option<Instant>,
    pub(crate) sweep_at: Instant,
    /// The tiles' reorder shifts land at once for one turn after a drop, while the model reorders under them.
    pub(crate) committing: bool,
    /// The accent a new folder takes as its colour (`Theme.gnomeAccentName`).
    pub(crate) accent: String,
    pub(crate) now: Instant,
    /// When the order the tiles show is next written to the state file.
    pub(crate) observed_due: Option<Instant>,
}

impl Dock {
    pub fn new(output: Place, prefs: Prefs, reduced: bool, now: Instant) -> Self {
        let icon = f64::from(prefs.size);
        let observed = prefs.state.observed.clone();
        Self {
            prefs,
            apps: Apps::default(),
            tracker: Tracker::default(),
            grouper: Grouper::with_observed_order(observed),
            launches: Launches::default(),
            tiles: BTreeMap::new(),
            output,
            icon,
            reduced,
            icon_effects: false,
            ready: false,
            rise: Animated::at(0.0, now),
            associations: BTreeMap::new(),
            pending: None,
            notifications: Vec::new(),
            players: Vec::new(),
            streams: Vec::new(),
            pointer: Pointer::Outside,
            hold: Hold::None,
            drag: Drag::Idle,
            tips: Tips::default(),
            menu: None,
            folder: FolderDock::default(),
            scroll: 0.0,
            last_wheel: None,
            effects: Vec::new(),
            refresh_due: None,
            sweep_at: now,
            committing: false,
            accent: "blue".to_owned(),
            now,
            observed_due: None,
        }
    }

    /// The first data is in: the groups are made and the dock slides in. Nothing enters before this, and the saved order is not
    /// disturbed by windows that were already open.
    pub fn show(&mut self, now: Instant) {
        if self.ready {
            return;
        }
        self.observed_due = Some(now + OBSERVE_AFTER);
        self.refresh_now(now);
        self.ready = true;
        self.rise.go_from(
            now,
            self.metrics().enter_offset(),
            0.0,
            self.ms(ENTER_MS),
            Curve::OutCubic,
        );
        self.refresh_now(now);
    }

    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    pub fn groups(&self) -> &[Group] {
        &self.grouper.groups
    }

    /// Where the tile of each window's group is, `[x, y, width, height]` in global logical pixels: the rectangle a window
    /// minimises toward and is restored from. A window whose group has no tile (the dock is empty) is not in the list.
    pub fn minimise_targets(&self, now: Instant) -> Vec<(WindowId, [f64; 4])> {
        let mut targets = Vec::new();
        for group in self.groups() {
            let Some(place) = self.tile_place(&group.id, now) else {
                continue;
            };
            for window in &group.windows {
                targets.push((*window, [place.x, place.y, place.width, place.height]));
            }
        }
        targets
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn icon_size(&self) -> f64 {
        self.icon
    }

    pub fn metrics(&self) -> Metrics {
        Metrics::new(self.icon)
    }

    /// What the dock has asked for since the last call.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn ms(&self, ms: u64) -> u64 {
        if self.reduced { 0 } else { ms }
    }

    // ---- what the dock is told ---------------------------------------------------------------------------------------

    /// The renderer's palette: with the glass one (a renderer that can blur) the icons have their effects.
    pub fn set_icon_effects(&mut self, effects: bool) {
        self.icon_effects = effects;
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced = reduced;
        for tile in self.tiles.values_mut() {
            tile.indicators.set_reduced(reduced);
        }
    }

    /// The output's rectangle (it changed size, or moved).
    pub fn set_output(&mut self, output: Place, now: Instant) {
        if self.output == output {
            return;
        }
        self.output = output;
        self.refresh_soon(now);
    }

    /// The preferences were read, or changed.
    pub fn set_prefs(&mut self, mut prefs: Prefs, now: Instant) {
        let apps = &self.apps;
        prefs.resolve(&|id| Grouper::pin_identity(apps, id));
        if self.prefs == prefs {
            return;
        }
        self.prefs = prefs;
        self.refresh_now(now);
    }

    pub fn set_apps(&mut self, apps: Apps, now: Instant) {
        self.apps = apps.keeping_games_of(&self.apps);
        let apps = &self.apps;
        self.prefs.resolve(&|id| Grouper::pin_identity(apps, id));
        self.refresh_soon(now);
    }

    /// The installed Steam games were read (`steam-games.py`'s answer): a game's window is told from the shortcut or has an entry made.
    pub fn set_games(&mut self, games: Vec<crate::steam::Game>, now: Instant) {
        self.apps = self.apps.with_games(games);
        let apps = &self.apps;
        self.prefs.resolve(&|id| Grouper::pin_identity(apps, id));
        self.refresh_soon(now);
    }

    /// The order the tiles show is kept in the state file half a second after the dock first shows, so it comes back in the
    /// same order (`orderCache`, `Dock.qml:323-334`).
    fn remember_order(&mut self) {
        let order: Vec<String> = self
            .grouper
            .groups
            .iter()
            .filter(|group| !group.exiting())
            .map(|group| group.id.clone())
            .collect();
        if order == self.prefs.state.observed {
            return;
        }
        self.prefs.state.observed = order;
        self.effects.push(Effect::Save {
            layout: self.prefs.layout.clone(),
            patch: None,
            state: Some(self.prefs.state.clone()),
        });
    }

    /// The desktop's accent colour, by name.
    pub fn set_accent(&mut self, accent: &str) {
        self.accent = accent.to_owned();
    }

    pub fn set_notifications(&mut self, notifications: Vec<Notification>) {
        self.notifications = notifications;
    }

    /// How far into the track each player that plays is, by bus name.
    pub fn set_positions(&mut self, positions: &[(String, f64)]) {
        for (bus, position) in positions {
            if let Some(player) = self.players.iter_mut().find(|player| &player.id == bus) {
                player.position = *position;
            }
        }
    }

    pub fn set_players(&mut self, players: Vec<Player>) {
        self.players = players;
    }

    pub fn set_streams(&mut self, streams: Vec<Stream>) {
        self.streams = streams;
    }

    /// The compositor's windows, in its order.
    pub fn set_windows(&mut self, windows: Vec<Window>, now: Instant) {
        let known: Vec<WindowId> = self.tracker.windows().map(|window| window.id).collect();
        for window in &windows {
            if !known.contains(&window.id) {
                self.associate_pending(window);
            }
        }
        let live: Vec<WindowId> = windows.iter().map(|window| window.id).collect();
        self.associations.retain(|window, _| live.contains(window));
        self.tracker.update(windows);
        self.refresh_soon(now);
    }

    /// What group a window belongs to by its app id alone.
    fn group_id_of(&self, window: &Window) -> String {
        let normalised = crate::apps::bare(&window.app_id);
        match self.apps.lookup(normalised) {
            Some(entry) => entry.group_id(),
            None => normalised.to_owned(),
        }
    }

    /// A window with no app id that appears while a launch waits belongs to that launch's group; one that names its group ends the
    /// wait if it is the group's (`associatePendingLaunchToplevel`).
    fn associate_pending(&mut self, window: &Window) {
        let Some((pending, _)) = self.pending.clone() else {
            return;
        };
        let group = self.group_id_of(window);
        if !group.is_empty() {
            if group == pending {
                self.end_pending();
            }
            return;
        }
        if self.associations.contains_key(&window.id) {
            return;
        }
        self.associations.insert(window.id, pending);
    }

    /// The launch no longer waits for a window.
    pub(crate) fn end_pending(&mut self) {
        if let Some((group, _)) = self.pending.take() {
            self.effects.push(Effect::EndFeedback { group });
        }
        self.associations.clear();
    }

    // ---- the groups --------------------------------------------------------------------------------------------------

    /// Asks for the groups to be made again in a moment, so a burst of updates is one pass (`refreshAppGroups`).
    pub fn refresh_soon(&mut self, now: Instant) {
        self.refresh_due.get_or_insert(now + DEBOUNCE);
    }

    /// Makes the groups again now (a drag's commit, a folder edit).
    pub fn refresh_now(&mut self, now: Instant) {
        self.refresh_due = None;
        let windows: Vec<Window> = self.tracker.windows().cloned().collect();
        let layout = self.prefs.layout.clone();
        let inputs = Inputs {
            pinned: &layout.pinned,
            order: &layout.order,
            folders: &layout.folders,
            windows: &windows,
            apps: &self.apps,
            startup_ready: self.ready,
            associations: &self.associations,
        };
        self.grouper.refresh(&inputs, now);
        // The icons' colours (the audio badge, the pin preview, a player's card) are read on a worker now, so they are there
        // when a tile or a menu first wants them.
        for group in &self.grouper.groups {
            bingux_ui::desktop::prefetch_icon_accent(&self.icon_name(group));
        }
        self.sync_tiles(now);
        self.update_icon_size();
        if self.drag.is_active() && self.drag_group_gone() {
            self.cancel_drag(now);
        }
    }

    pub(crate) fn pinned_count(&self) -> usize {
        self.grouper
            .groups
            .iter()
            .filter(|group| Grouper::is_pinned(&self.apps, &self.prefs.layout.pinned, group))
            .count()
    }

    fn update_icon_size(&mut self) {
        let groups = self.grouper.groups.len();
        let size = layout::icon_size_for_width(
            self.output.width,
            groups,
            self.pinned_count(),
            f64::from(self.prefs.size),
        );
        self.icon = size;
    }

    /// Makes a tile for each group and moves each tile's presence: it comes in, goes out, or comes back.
    fn sync_tiles(&mut self, now: Instant) {
        let reduced = self.reduced;
        let count = self.grouper.groups.len();
        let ids: Vec<String> = self
            .grouper
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        self.tiles.retain(|id, _| ids.contains(id));
        let ms_presence = self.ms(PRESENCE_MS);
        for (index, group) in self.grouper.groups.iter().enumerate() {
            let direction = if count < 2 {
                0.0
            } else if (index as f64) < (count as f64 - 1.0) / 2.0 {
                1.0
            } else {
                -1.0
            };
            let tile = self.tiles.entry(group.id.clone()).or_insert_with(|| {
                let mut tile = Tile::new(now, reduced);
                tile.slide = direction;
                if group.entering() {
                    tile.progress = Animated::at(0.0, now);
                    tile.entering = true;
                }
                tile
            });
            match group.presence {
                Presence::Exiting => {
                    if tile.progress.target() > 0.0 {
                        // The direction is kept when an unfinished motion turns round.
                        if (tile.progress.value(now) - 1.0).abs() < f64::EPSILON {
                            tile.slide = direction;
                        }
                        tile.entering = false;
                        tile.progress.go(now, 0.0, ms_presence, Curve::InOutCubic);
                    }
                }
                Presence::Entering | Presence::Settled => {
                    if tile.progress.target() < 1.0 {
                        if (tile.progress.value(now) - 0.0).abs() < f64::EPSILON && !tile.entering {
                            tile.slide = direction;
                        }
                        tile.entering = true;
                        tile.progress.go(now, 1.0, ms_presence, Curve::OutCubic);
                    }
                }
            }
        }
    }

    fn drag_group_gone(&self) -> bool {
        self.drag.id().is_some_and(|id| {
            !self
                .grouper
                .groups
                .iter()
                .any(|group| group.id == id && !group.exiting())
        })
    }

    /// Everything the model does on its own clock: the refresh, the launches, the tooltip, the motion that ends.
    pub fn tick(&mut self, now: Instant) {
        self.now = now;
        if self.refresh_due.is_some_and(|due| due <= now) {
            self.refresh_now(now);
        }
        if self.observed_due.is_some_and(|due| due <= now) {
            self.observed_due = None;
            self.remember_order();
        }
        self.finish_exits(now);
        self.tick_launches(now);
        self.tick_pointer(now);
        self.tick_tooltip(now);
        for tile in self.tiles.values_mut() {
            tile.indicators.tick(now);
            if tile.entering && !tile.progress.running(now) && tile.progress.target() >= 1.0 {
                tile.entering = false;
            }
        }
        self.committing = false;
        self.sync_motion(now);
    }

    fn finish_exits(&mut self, now: Instant) {
        let finished: Vec<String> = self
            .grouper
            .groups
            .iter()
            .filter(|group| {
                group.exiting()
                    && self.tiles.get(&group.id).is_some_and(|tile| {
                        !tile.progress.running(now) && tile.progress.target() <= 0.0
                    })
            })
            .map(|group| group.id.clone())
            .collect();
        let overdue = self.grouper.overdue_exits(now, EXIT_LIMIT);
        for id in finished.into_iter().chain(overdue) {
            if self.drag.is_active() {
                self.cancel_drag(now);
            }
            if self.grouper.finish_exit(&id) {
                self.tiles.remove(&id);
                self.update_icon_size();
            }
        }
    }

    fn tick_launches(&mut self, now: Instant) {
        if let Some((_, deadline)) = &self.pending
            && *deadline <= now
        {
            self.end_pending();
            self.refresh_soon(now);
        }
        if now >= self.sweep_at + launch::SWEEP {
            self.sweep_at = now;
            let groups = self.grouper.groups.clone();
            let windows = move |id: &str| {
                groups
                    .iter()
                    .find(|group| group.id == id)
                    .map(|group| group.windows.clone())
                    .unwrap_or_default()
            };
            let names: HashMap<String, String> = self
                .grouper
                .groups
                .iter()
                .map(|group| (group.id.clone(), self.display_name(group)))
                .collect();
            let name = move |id: &str| names.get(id).cloned().unwrap_or_default();
            let notices = self.launches.sweep(now, &windows, &name);
            for notice in notices {
                self.effects.push(Effect::Notify(notice));
            }
        }
    }

    fn tick_tooltip(&mut self, now: Instant) {
        let dragging = self.drag.is_active();
        let menu = self.menu.as_ref().map(|(id, _)| id.clone());
        let changes = self
            .tips
            .tick(now, &|tile| !dragging && menu.as_deref() != Some(tile));
        for change in changes {
            let card = match change {
                tips::Change::Show { tile } => self.tooltip_for(&tile, true, now),
                tips::Change::Move { tile } => self.tooltip_for(&tile, false, now),
                tips::Change::Hide => Some(TooltipCard::Hide),
            };
            if let Some(card) = card {
                self.effects.push(Effect::Tooltip(card));
            }
        }
    }

    fn tooltip_for(&self, tile: &str, show: bool, now: Instant) -> Option<TooltipCard> {
        let group = self.grouper.groups.iter().find(|group| group.id == tile)?;
        let text = self.tooltip_text(group);
        let place = self.tile_place(tile, now)?;
        Some(if show {
            TooltipCard::Show { text, tile: place }
        } else {
            TooltipCard::Move { text, tile: place }
        })
    }

    /// The text of a tile's tooltip (`tooltipText`).
    pub fn tooltip_text(&self, group: &Group) -> String {
        if group.folder {
            return self
                .prefs
                .layout
                .folders
                .iter()
                .find(|folder| folder.id == group.id)
                .map(|folder| folder.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| folders::DEFAULT_NAME.to_owned());
        }
        let mut text = self.app_name(group);
        if self.playing(group) {
            text.push_str(" · Playing audio");
        }
        let count = self.notification_count(group);
        if count > 0 {
            text.push_str(&format!(" · {count} notifications"));
        }
        if self.launches.failure(&group.id).is_some() {
            text.push_str(" - Could not open; click to retry");
        }
        text
    }

    /// The text a tile is called: its presentation's label, else its entry's name, else what the window is called.
    pub fn app_name(&self, group: &Group) -> String {
        let (label, icon) = self.label_and_icon(group);
        self.prefs
            .presentation(&group.identity(), &label, &icon)
            .label
    }

    fn label_and_icon(&self, group: &Group) -> (String, String) {
        match &group.entry {
            Some(entry) => (entry.name.clone(), entry.icon.clone()),
            None => (
                if group.display_name.is_empty() {
                    group.id.clone()
                } else {
                    group.display_name.clone()
                },
                "application-x-executable".to_owned(),
            ),
        }
    }

    /// The icon name or path a group's tile shows.
    pub fn icon_name(&self, group: &Group) -> String {
        let (label, icon) = self.label_and_icon(group);
        self.prefs
            .presentation(&group.identity(), &label, &icon)
            .icon
    }

    pub(crate) fn display_name(&self, group: &Group) -> String {
        group
            .entry
            .as_ref()
            .map_or_else(|| group.display_name.clone(), |entry| entry.name.clone())
    }

    fn app_ids(&self, group: &Group) -> Vec<String> {
        group
            .windows
            .iter()
            .filter_map(|id| self.tracker.window(*id))
            .map(|window| window.app_id.clone())
            .collect()
    }

    /// How many notifications are the group's.
    pub fn notification_count(&self, group: &Group) -> usize {
        let identities = matching::identities(group, &self.app_ids(group));
        matching::notification_count(
            &self.notifications,
            &identities,
            group.entry.as_ref().map(|entry| entry.name.as_str()),
        )
    }

    /// The players that are the group's (`MediaMatch.matches`).
    pub fn players_of(&self, group: &Group) -> Vec<Player> {
        let identities = matching::identities(group, &self.app_ids(group));
        let name = group.entry.as_ref().map(|entry| entry.name.as_str());
        self.players
            .iter()
            .filter(|player| player.is_of(&identities, name))
            .cloned()
            .collect()
    }

    /// The newest notifications that are the group's: the cards of its app menu.
    pub fn notification_cards(&self, group: &Group) -> Vec<Card> {
        let identities = matching::identities(group, &self.app_ids(group));
        matching::notification_cards(
            &self.notifications,
            &identities,
            group.entry.as_ref().map(|entry| entry.name.as_str()),
            CARDS,
        )
    }

    fn playing(&self, group: &Group) -> bool {
        let identities = matching::identities(group, &self.app_ids(group));
        let name = group.entry.as_ref().map(|entry| entry.name.as_str());
        self.streams
            .iter()
            .any(|stream| matching::plays(stream, &identities, name))
    }

    // ---- motion ------------------------------------------------------------------------------------------------------

    /// Moves each tile's numbers toward what the state now says, as the QML's behaviours do.
    fn sync_motion(&mut self, now: Instant) {
        let dragging_id = self.drag.id().map(str::to_owned);
        let lift = self.drag.lift(now);
        let committing = self.committing;
        let (scale_ms, reorder_ms, fade_ms) = (
            self.ms(MOTION_MS),
            if committing { 0 } else { self.ms(REORDER_MS) },
            self.ms(MOTION_MS),
        );
        let preview = self.drag.preview();
        let moving = dragging_id.as_deref().and_then(|id| self.group_index(id));
        let count = self.grouper.groups.len();
        let pinned = self.pinned_count();
        let preview_pinned = self.preview_pinned_count();
        let item = self.metrics().item();
        let hover_folder = self.drag.hover_target().map(str::to_owned);
        let groups = self.grouper.groups.clone();
        for (index, group) in groups.iter().enumerate() {
            let failure = self.launches.failure(&group.id).is_some();
            let windows: Vec<(WindowId, bool)> = group
                .windows
                .iter()
                .map(|id| {
                    (
                        *id,
                        self.tracker
                            .window(*id)
                            .is_some_and(|window| window.focused),
                    )
                })
                .collect();
            let launching = self.launches.launching(&group.id);
            let notifications = if group.windows.is_empty() {
                0
            } else {
                self.notification_count(group)
            };
            let audio = self.playing(group);
            let pin_preview = dragging_id.as_deref() == Some(group.id.as_str())
                && self.drop_pinned()
                && !Grouper::is_pinned(&self.apps, &self.prefs.layout.pinned, group);
            let is_dragged = dragging_id.as_deref() == Some(group.id.as_str());
            let has_entry = group.entry.is_some();
            let shift = match (moving, preview) {
                (Some(moving), Some(preview))
                    if !is_dragged && hover_folder.as_deref() != Some(group.id.as_str()) =>
                {
                    layout::reorder_shift(
                        index,
                        moving,
                        preview,
                        pinned,
                        preview_pinned,
                        count,
                        item,
                    )
                }
                _ => 0.0,
            };
            let Some(tile) = self.tiles.get_mut(&group.id) else {
                continue;
            };
            tile.indicators.update(&windows, launching, now);
            let enabled = !tile.entering && !group.exiting();
            let target_scale = if is_dragged { 1.06 } else { 1.0 };
            if enabled {
                tile.scale.go(now, target_scale, scale_ms, Curve::OutCubic);
            } else {
                tile.scale.set(now, target_scale);
            }
            let progress = tile.progress.value(now);
            let presence = if group.exiting() {
                ((progress - 0.7) / 0.3).max(0.0)
            } else {
                progress
            };
            let factor = if is_dragged && has_entry {
                1.0 - lift
            } else if dragging_id.is_some() && !is_dragged {
                0.65
            } else {
                1.0
            };
            let target_opacity = presence * factor;
            if enabled && !is_dragged {
                tile.opacity
                    .go(now, target_opacity, fade_ms, Curve::OutCubic);
            } else {
                tile.opacity.set(now, target_opacity);
            }
            tile.shift.go(now, shift, reorder_ms, Curve::OutCubic);
            let fade = |shown: bool, out: u64| if shown { fade_ms } else { out };
            tile.notifications.go(
                now,
                if notifications > 0 { 1.0 } else { 0.0 },
                fade(notifications > 0, fade_ms),
                Curve::Linear,
            );
            tile.audio.go(
                now,
                if audio { 1.0 } else { 0.0 },
                fade(audio, if self.reduced { 0 } else { AUDIO_FADE_MS }),
                Curve::Linear,
            );
            tile.failure
                .go(now, if failure { 1.0 } else { 0.0 }, fade_ms, Curve::Linear);
            tile.pin.go(
                now,
                if pin_preview { 1.0 } else { 0.0 },
                fade_ms,
                Curve::Linear,
            );
        }
        self.sync_drag_motion(now);
    }

    /// When the dock next has something to do without any input, or `None` when it is still.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let mut due = self.refresh_due;
        due = sooner(due, self.tips.next_wake());
        due = sooner(due, self.launches.next_sweep(self.sweep_at));
        due = sooner(due, self.pending.as_ref().map(|(_, deadline)| *deadline));
        due = sooner(due, self.menu.as_ref().and_then(|(_, at)| *at));
        due = sooner(due, self.observed_due);
        due = sooner(due, self.drag.next_wake());
        due = sooner(due, self.folder.next_wake());
        if self.committing || self.motion_running(now) {
            due = sooner(due, Some(now));
        }
        for group in &self.grouper.groups {
            if group.exiting() {
                due = sooner(due, Some(now + Duration::from_millis(50)));
            }
        }
        due
    }

    /// Whether anything of the dock moves at `now`.
    pub fn motion_running(&self, now: Instant) -> bool {
        self.rise.running(now)
            || self.drag.running(now)
            || self.tiles.values().any(|tile| {
                tile.progress.running(now)
                    || tile.scale.running(now)
                    || tile.opacity.running(now)
                    || tile.shift.running(now)
                    || tile.notifications.running(now)
                    || tile.audio.running(now)
                    || tile.failure.running(now)
                    || tile.pin.running(now)
                    || tile.indicators.running(now)
                    || tile.indicators.next_frame(now).is_some()
            })
    }

    // ---- layout ------------------------------------------------------------------------------------------------------

    pub(crate) fn group_index(&self, id: &str) -> Option<usize> {
        self.grouper.groups.iter().position(|group| group.id == id)
    }

    pub(crate) fn group(&self, id: &str) -> Option<&Group> {
        self.grouper.groups.iter().find(|group| group.id == id)
    }

    pub(crate) fn is_pinned(&self, group: &Group) -> bool {
        Grouper::is_pinned(&self.apps, &self.prefs.layout.pinned, group)
    }

    /// How many pinned tiles there would be if the dragged one landed where the preview is (`previewPinnedCount`).
    pub(crate) fn preview_pinned_count(&self) -> usize {
        let pinned = self.pinned_count();
        let Some(source) = self.drag.id().and_then(|id| self.group_index(id)) else {
            return pinned;
        };
        let Some(preview) = self.drag.preview() else {
            return pinned;
        };
        let preview_pinned = self
            .grouper
            .groups
            .get(preview)
            .is_some_and(|group| self.is_pinned(group));
        let source_pinned = self.is_pinned(&self.grouper.groups[source]);
        (pinned + usize::from(preview_pinned)).saturating_sub(usize::from(source_pinned))
    }

    /// Whether dropping the dragged tile now would leave it pinned (`dropPinned`).
    pub(crate) fn drop_pinned(&self) -> bool {
        self.drag
            .drop_index()
            .and_then(|index| self.grouper.groups.get(index))
            .is_some_and(|group| self.is_pinned(group))
    }

    pub(crate) fn progress_list(&self, now: Instant) -> Vec<f64> {
        self.grouper
            .groups
            .iter()
            .map(|group| {
                self.tiles
                    .get(&group.id)
                    .map_or(1.0, |tile| tile.progress.value(now))
            })
            .collect()
    }

    pub(crate) fn row(&self, now: Instant) -> Row {
        layout::row(
            &self.progress_list(now),
            self.pinned_count(),
            self.metrics().item(),
        )
    }

    /// The surface's width and where its left edge is on the output, from the row now.
    pub fn surface_extent(&self, now: Instant) -> (f64, f64) {
        let metrics = self.metrics();
        let row = self.row(now);
        layout::surface_extent(
            self.output.width,
            row.width,
            metrics.item_padding(),
            0.0,
            self.prefs.alignment,
        )
    }

    /// Whether there is anything to draw: the surface is not shown while the dock is empty.
    pub fn visible(&self) -> bool {
        !self.grouper.groups.is_empty()
    }

    /// The surface's rectangle on the output, in global logical pixels, with the slide-in at `now`.
    pub fn surface_rect(&self, now: Instant) -> Place {
        let metrics = self.metrics();
        let (width, x) = self.surface_extent(now);
        Place {
            x: self.output.x + x,
            y: self.output.y + self.output.height - metrics.bottom_gap() - metrics.surface_height()
                + self.rise.value(now),
            width: if self.visible() { width } else { 0.0 },
            height: metrics.surface_height(),
        }
    }

    /// How far the row is scrolled, kept inside what the row can scroll.
    pub(crate) fn scroll_extent(&self, now: Instant) -> f64 {
        let (width, _) = self.surface_extent(now);
        let viewport = width - self.metrics().item_padding() * 2.0;
        (self.row(now).width - viewport).max(0.0)
    }

    pub(crate) fn scrolled(&self, now: Instant) -> f64 {
        self.scroll.clamp(0.0, self.scroll_extent(now))
    }

    /// Where a tile is in global logical pixels (its slot, over the whole height of the surface).
    pub(crate) fn tile_place(&self, id: &str, now: Instant) -> Option<Place> {
        let index = self.group_index(id)?;
        let row = self.row(now);
        let slot = row.slots.get(index)?;
        let metrics = self.metrics();
        let surface = self.surface_rect(now);
        let item = metrics.item();
        let tile = self.tiles.get(id)?;
        let x = surface.x + metrics.item_padding() - self.scrolled(now)
            + slot.x
            + tile.shift.value(now)
            + (slot.width - item) / 2.0;
        Some(Place {
            x,
            y: surface.y + metrics.item_padding(),
            width: item,
            height: item,
        })
    }

    /// What the app menu of the tile `id` hangs from: the tile's column and the dock's surface. The card stands one gap over the
    /// surface's top, not over the tile's, which is the surface's padding lower (`DockAppMenu.qml:41`: `dockTopFromBottom` is the
    /// surface's).
    pub(crate) fn menu_anchor(&self, id: &str, now: Instant) -> Option<Place> {
        let tile = self.tile_place(id, now)?;
        let surface = self.surface_rect(now);
        Some(Place {
            x: tile.x,
            y: surface.y,
            width: tile.width,
            height: surface.height,
        })
    }

    // ---- what is drawn -----------------------------------------------------------------------------------------------

    /// The frame at `now`.
    pub fn view(&self, now: Instant) -> DockStrip {
        let metrics = self.metrics();
        let row = self.row(now);
        let (width, _) = self.surface_extent(now);
        let scroll = self.scrolled(now);
        let mut tiles = Vec::with_capacity(self.grouper.groups.len());
        for (index, group) in self.grouper.groups.iter().enumerate() {
            let Some(tile) = self.tiles.get(&group.id) else {
                continue;
            };
            let slot = row.slots[index];
            let dragged = self.drag.id() == Some(group.id.as_str());
            let shift = if dragged {
                self.drag.translate(now)
            } else {
                tile.shift.value(now)
            };
            let progress = tile.progress.value(now);
            let slide = tile.slide * (metrics.item() / 2.0 + layout::SPACING) * (1.0 - progress);
            tiles.push(TileView {
                id: group.id.clone(),
                x: slot.x as f32,
                slot: slot.width as f32,
                shift: shift as f32,
                slide: slide as f32,
                opacity: tile.opacity.value(now).clamp(0.0, 1.0) as f32,
                scale: tile.scale.value(now) as f32,
                plate: self.plate(group),
                ring: self.drag.ring(&group.id, group.folder, now) as f32,
                body: self.body(group, tile, now),
                indicators: tile.indicators.view(now).into(),
                name: self.accessible_name(group),
                description: self.accessible_description(group),
            });
        }
        // The dragged tile is over the others.
        if let Some(position) = tiles
            .iter()
            .position(|tile| self.drag.id() == Some(tile.id.as_str()))
        {
            let dragged = tiles.remove(position);
            tiles.push(dragged);
        }
        let pinned = self.pinned_count();
        let count = self.grouper.groups.len();
        let divider = if self.drag.id().is_some() {
            let preview_pinned = self.preview_pinned_count();
            let opacity = if preview_pinned > 0 && preview_pinned < count {
                1.0
            } else {
                0.0
            };
            (opacity > 0.0).then(|| {
                (
                    layout::divider_x(
                        preview_pinned as f64 * metrics.item(),
                        preview_pinned,
                        row.section_gap,
                    ) as f32,
                    opacity,
                )
            })
        } else {
            (row.section_presence > 0.0).then(|| {
                (
                    layout::divider_x(row.pinned_width, pinned, row.section_gap) as f32,
                    row.section_presence as f32,
                )
            })
        };
        DockStrip {
            icon: self.icon as f32,
            item: metrics.item() as f32,
            width: width as f32,
            height: metrics.surface_height() as f32,
            origin: (metrics.item_padding() - scroll) as f32,
            tiles,
            divider,
            accent: None,
        }
    }

    fn plate(&self, group: &Group) -> Plate {
        if self.hold.is_pressed(&group.id) {
            return Plate::Pressed;
        }
        let hovered = self.pointer.tile() == Some(group.id.as_str())
            || self.menu.as_ref().is_some_and(|(id, _)| id == &group.id);
        if hovered && !self.drag.is_active() {
            return Plate::Hover;
        }
        if hovered {
            return Plate::Hover;
        }
        let active = group.windows.iter().any(|id| {
            self.tracker
                .window(*id)
                .is_some_and(|window| window.focused)
        });
        if active { Plate::Active } else { Plate::Clear }
    }

    fn body(&self, group: &Group, tile: &Tile, now: Instant) -> Body {
        if group.folder {
            return Body::Folder(self.folder_body(group, now));
        }
        let (label, icon) = self.label_and_icon(group);
        let presentation = self.prefs.presentation(&group.identity(), &label, &icon);
        let count = self.notification_count(group) as u32;
        Body::App(AppBody {
            icon: presentation.icon,
            show_icon: presentation.show_icon,
            label: presentation.show_text.then_some(presentation.label),
            faded: self.launches.failure(&group.id).is_some(),
            badges: Badges {
                notifications: (count.max(1), tile.notifications.value(now) as f32),
                audio: tile.audio.value(now) as f32,
                failure: tile.failure.value(now) as f32,
                pin: tile.pin.value(now) as f32,
                steam: f32::from(u8::from(
                    group
                        .entry
                        .as_ref()
                        .is_some_and(|entry| !entry.steam_app_id.is_empty()),
                )),
            },
            effects: self.icon_effects,
        })
    }

    pub(crate) fn member_icon(&self, app: &str) -> String {
        let identity = Grouper::pin_identity(&self.apps, app);
        let entry: Option<Entry> = self
            .grouper
            .member_groups
            .get(&identity)
            .and_then(|group| group.entry.clone())
            .or_else(|| self.apps.lookup(app).cloned());
        let (label, icon) = entry.as_ref().map_or_else(
            || (app.to_owned(), "application-x-executable".to_owned()),
            |entry| (entry.name.clone(), entry.icon.clone()),
        );
        let icon = if icon.is_empty() {
            "application-x-executable".to_owned()
        } else {
            icon
        };
        self.prefs.presentation(&identity, &label, &icon).icon
    }

    /// Whether the member app has the focus (`folderAppState`).
    pub(crate) fn member_active(&self, app: &str) -> bool {
        let identity = Grouper::pin_identity(&self.apps, app);
        self.grouper
            .member_groups
            .get(&identity)
            .is_some_and(|group| {
                group.windows.iter().any(|id| {
                    self.tracker
                        .window(*id)
                        .is_some_and(|window| window.focused)
                        || self.tracker.active_window(&[*id]) == Some(*id)
                })
            })
    }

    fn folder_body(&self, group: &Group, now: Instant) -> FolderBody {
        let Some(folder) = folders::find(&self.prefs.layout.folders, &group.id) else {
            return FolderBody::default();
        };
        let preview = folders::preview(folder.apps.len(), self.icon as f32);
        let minis = folder
            .apps
            .iter()
            .take(preview.shown)
            .map(|app| Mini {
                icon: self.member_icon(app),
                active: self.member_active(app),
            })
            .collect();
        let active = folder.apps.iter().position(|app| self.member_active(app));
        FolderBody {
            color: folder.color.clone(),
            size: self.icon as f32,
            pulse: self
                .drag
                .folder_pulse(
                    &group.id,
                    now,
                    self.folder.member_drop() == Some(group.id.as_str()),
                )
                .map(|pulse| pulse as f32),
            open: self.folder.open_id() == Some(group.id.as_str()),
            minis,
            more: preview.more,
            columns: preview.columns,
            outside_active: active
                .filter(|index| *index >= preview.shown)
                .map(|index| self.member_icon(&folder.apps[index])),
        }
    }

    fn accessible_name(&self, group: &Group) -> String {
        if group.folder {
            return self.tooltip_folder_name(&group.id);
        }
        group
            .entry
            .as_ref()
            .map(|entry| entry.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                if group.display_name.is_empty() {
                    group.id.clone()
                } else {
                    group.display_name.clone()
                }
            })
    }

    fn tooltip_folder_name(&self, id: &str) -> String {
        folders::find(&self.prefs.layout.folders, id)
            .map(|folder| folder.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| folders::DEFAULT_NAME.to_owned())
    }

    fn accessible_description(&self, group: &Group) -> String {
        let mut text = String::new();
        if group.folder {
            let count = folders::find(&self.prefs.layout.folders, &group.id)
                .map_or(0, |folder| folder.apps.len());
            text.push_str(&format!("Folder with {count} apps. "));
        }
        if self.playing(group) {
            text.push_str("Playing audio. ");
        }
        let notifications = self.notification_count(group);
        if notifications > 0 {
            text.push_str(&format!("{notifications} notifications"));
        }
        text
    }

    // ---- actions on windows and apps ---------------------------------------------------------------------------------

    pub(crate) fn act(&mut self, acts: Vec<Act>) {
        for act in acts {
            self.effects.push(Effect::Window(act));
        }
    }

    /// A click on an app's tile, by `desktop.dock_click`.
    pub(crate) fn click_app(&mut self, id: &str, now: Instant) {
        let Some(group) = self.group(id).cloned() else {
            return;
        };
        match self.prefs.click {
            Click::Launch => self.launch(id, true, now),
            Click::Focus => match self.tracker.focus(&group.windows) {
                Some(acts) => self.act(acts),
                None => self.launch(id, false, now),
            },
            Click::Toggle => self.toggle(id, now),
        }
    }

    pub fn toggle(&mut self, id: &str, now: Instant) {
        let Some(group) = self.group(id).cloned() else {
            return;
        };
        match self.tracker.toggle(&group.id, &group.windows) {
            Some(acts) => self.act(acts),
            None => self.launch(id, false, now),
        }
    }

    pub(crate) fn middle_click(&mut self, id: &str, now: Instant) {
        match self.prefs.middle {
            Middle::Launch => self.launch(id, true, now),
            Middle::Close => {
                let windows = self
                    .group(id)
                    .map(|group| group.windows.clone())
                    .unwrap_or_default();
                self.act(windows.into_iter().map(Act::Close).collect());
            }
            Middle::Nothing => {}
        }
    }

    /// Starts an app (`launch`): the attempt waits for a window, the compositor is told, the program is started, and the tile's
    /// icon grows.
    pub fn launch(&mut self, id: &str, new_window: bool, now: Instant) {
        let Some(group) = self.group(id).cloned() else {
            return;
        };
        self.launch_group(group, new_window, now);
    }

    /// As [`launch`](Self::launch), for a group the strip may not hold: an app of a folder.
    pub(crate) fn launch_group(&mut self, group: Group, new_window: bool, now: Instant) {
        let name = self.display_name(&group);
        let serial =
            self.launches
                .begin(&group.id, &name, group.windows.clone(), Reporter::Dock, now);
        let Some(entry) = group.entry.clone() else {
            let notice = self.launches.fail(
                &group.id,
                serial,
                launch::NOT_FOUND,
                &group.windows,
                &name,
                now,
            );
            self.effects.extend(notice.map(Effect::Notify));
            return;
        };
        if self.pending.is_some() {
            self.associations.clear();
        }
        self.pending = Some((group.id.clone(), now + launch::TIMEOUT));
        self.effects.push(Effect::EndFeedback {
            group: group.id.clone(),
        });
        self.effects.push(Effect::BeginFeedback {
            group: group.id.clone(),
            desktop_id: entry.id.clone(),
        });
        self.effects.push(Effect::Launch {
            group: group.id.clone(),
            serial,
            desktop_id: entry.id,
            new_window,
        });
        self.dismiss_tooltip(now);
        if !self.reduced {
            self.effects.push(Effect::LaunchGrowth { group: group.id });
        }
    }

    /// A launch that something else began (search, a notification): the tile shows the pill until its window comes.
    pub fn begin_external_launch(&mut self, app_id: &str, name: &str, now: Instant) -> bool {
        let Some(entry) = self.apps.lookup(app_id).cloned() else {
            return false;
        };
        let group_id = entry.group_id();
        let windows = self
            .group(&group_id)
            .map(|group| group.windows.clone())
            .unwrap_or_default();
        let name = if name.is_empty() {
            entry.name.as_str()
        } else {
            name
        };
        self.launches
            .begin(&group_id, name, windows, Reporter::Other, now);
        true
    }

    pub fn end_external_launch(&mut self, app_id: &str) {
        if let Some(entry) = self.apps.lookup(app_id) {
            let group_id = entry.group_id();
            self.launches.end_external(&group_id);
        }
    }

    /// The program of a launch failed or said it did.
    pub fn launch_failed(&mut self, group: &str, serial: u64, message: &str, now: Instant) {
        let windows = self
            .group(group)
            .map(|group| group.windows.clone())
            .unwrap_or_default();
        let name = self
            .group(group)
            .map(|group| self.display_name(group))
            .unwrap_or_default();
        if let Some(notice) = self
            .launches
            .fail(group, serial, message, &windows, &name, now)
        {
            self.effects.push(Effect::Notify(notice));
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| pending == group)
        {
            self.end_pending();
        }
    }

    /// The loading row's "×".
    pub fn cancel_launch(&mut self, group: &str) -> bool {
        let cancelled = self.launches.cancel(group);
        if cancelled
            && self
                .pending
                .as_ref()
                .is_some_and(|(pending, _)| pending == group)
        {
            self.end_pending();
        }
        cancelled
    }

    /// Whether a launch of the group waits.
    pub fn launching(&self, group: &str) -> bool {
        self.launches.launching(group)
    }

    pub(crate) fn dismiss_tooltip(&mut self, now: Instant) {
        for change in self.tips.dismiss(now) {
            if matches!(change, tips::Change::Hide) {
                self.effects.push(Effect::Tooltip(TooltipCard::Hide));
            }
        }
    }

    // ---- pins and saved layout ---------------------------------------------------------------------------------------

    /// The saved layout as the dock holds it.
    pub fn saved_layout(&self) -> Layout {
        self.prefs.layout.clone()
    }

    /// Saves `next` and shows it now.
    pub(crate) fn save(&mut self, next: Layout, now: Instant) {
        let before = std::mem::replace(&mut self.prefs.layout, next.clone());
        let patch = self.prefs.patch(&before, &next);
        let state = (!self.prefs.saved).then(|| {
            let apps = &self.apps;
            self.prefs
                .state_after(&before, &next, &|id| Grouper::pin_identity(apps, id))
        });
        if let Some(state) = &state {
            self.prefs.state = state.clone();
        }
        self.effects.push(Effect::Save {
            layout: next,
            patch,
            state,
        });
        self.refresh_now(now);
    }

    /// Pins or unpins an app (`setPinned`); nothing changes for an app with no desktop entry that is not pinned.
    pub fn set_pinned(&mut self, id: &str, pinned: bool, now: Instant) {
        let Some(group) = self.group(id).cloned() else {
            return;
        };
        if pinned && group.entry.is_none() {
            return;
        }
        let identity = Grouper::pin_identity(&self.apps, &group.identity());
        if identity.is_empty() {
            return;
        }
        let mut layout = self.saved_layout();
        layout
            .pinned
            .retain(|value| Grouper::pin_identity(&self.apps, value) != identity);
        if pinned {
            layout.pinned.push(identity);
        }
        self.save(layout, now);
    }

    /// Pins or unpins an app by desktop id, for a request from another surface.
    pub fn pin_by_id(&mut self, app_id: &str, pinned: bool, now: Instant) {
        let Some(entry) = self.apps.lookup(app_id).cloned() else {
            return;
        };
        let identity = entry.identity().to_owned();
        let mut layout = self.saved_layout();
        layout
            .pinned
            .retain(|value| Grouper::pin_identity(&self.apps, value) != identity);
        if pinned {
            layout.pinned.push(identity);
        }
        self.save(layout, now);
    }

    /// Moves a tile to `destination` in its section (`moveGroup`), or into the other section when `pinned` says so.
    pub fn move_group(&mut self, id: &str, destination: usize, pinned: Option<bool>, now: Instant) {
        let mut ids: Vec<String> = self
            .grouper
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect();
        let Some(source) = ids.iter().position(|other| other == id) else {
            return;
        };
        if destination >= ids.len() {
            return;
        }
        let mut layout = self.saved_layout();
        let mut destination = destination;
        match pinned {
            Some(pinned) => {
                let group = self.grouper.groups[source].clone();
                if pinned != self.is_pinned(&group) && (!pinned || group.entry.is_some()) {
                    let identity = Grouper::pin_identity(&self.apps, &group.identity());
                    layout
                        .pinned
                        .retain(|value| Grouper::pin_identity(&self.apps, value) != identity);
                    if pinned {
                        layout.pinned.push(identity);
                    }
                }
            }
            None => {
                destination = layout::section_destination(
                    source,
                    destination,
                    self.pinned_count(),
                    ids.len(),
                );
                if source == destination {
                    return;
                }
            }
        }
        let moved = ids.remove(source);
        ids.insert(destination, moved);
        let kept: Vec<String> = layout
            .order
            .iter()
            .filter(|old| !ids.contains(old))
            .cloned()
            .collect();
        layout.order = ids.into_iter().chain(kept).collect();
        self.committing = true;
        self.save(layout, now);
    }
}
