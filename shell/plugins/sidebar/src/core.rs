//! The sidebar's controller: opened or closed, how far out, which panel, and where every surface of it goes.
//!
//! It is `TerminalSidebar.qml`'s root without the tree: the state, the gesture's outcomes, the slide, the focus rules and the
//! panel window's, sensor's, pill's and corners' placement. Each turn it computes a [`Plan`] (where every surface is) from the
//! state and writes to the host what changed since the last plan, so nothing is written while nothing moves.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::{
    Anchor, Edge as RoomEdge, Handle, Input, Margin, Nid, Rect, Size, SurfaceId,
};
use bingux_ui::embed::Shared;

use crate::anim::Tween;
use crate::art::{self, Art, CornerArt, Palette, PillArt};
use crate::face::Face;
use crate::geometry::{
    self, BAR_HEIGHT, Edge, Fractions, Insets, PILL_THICKNESS, Screen, corner_size, panel_rect,
    pill_size, pill_start, revealed, sensor_width, slide,
};
use crate::gesture::{Area, Finish, Gesture, Phase, World};
use crate::panel::Panel;
use crate::prefs::Prefs;
use crate::saved::{self, Saved};
use crate::store::Store;
use bingux_shell_host::Curve;

/// How long the panel slides in or out (`slide`, `:571-577`).
pub const SLIDE: Duration = Duration::from_millis(180);
/// How long the panel asks for the keyboard when it opens (`focusRelease`, `:566-570`).
pub const FOCUS_GRAB: Duration = Duration::from_millis(150);
/// The pill is 8 px from the edge while it slides in (`GripArtwork`).
const PILL_SLIDE: f64 = 8.0;

/// A part of the sidebar that is a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Panel,
    Sensor,
    Grab,
    Pill,
    CornerLeft,
    CornerRight,
    /// The 1 px outline outside the panel's edge (`TerminalSidebar.qml:705-715`): a surface of its own, because the panel's
    /// picture ends at its edge and the outline lies beyond it.
    Line,
}

impl Part {
    /// Every part.
    pub const ALL: [Part; 7] = [
        Part::Panel,
        Part::Sensor,
        Part::Grab,
        Part::Pill,
        Part::CornerLeft,
        Part::CornerRight,
        Part::Line,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

/// The surfaces of the parts and their nodes, filled in as the host makes them.
#[derive(Default)]
pub struct Parts {
    ids: [Cell<Option<SurfaceId>>; 7],
    nodes: [Cell<Option<Nid>>; 7],
    /// Where the panel's top left is in its output, slide included: what a row's place in the panel's pixels is added to.
    pub panel_origin: Cell<(f64, f64)>,
}

impl Parts {
    /// Records the surface of `part`.
    pub fn set_surface(&self, part: Part, id: SurfaceId) {
        self.ids[part.index()].set(Some(id));
    }

    /// Records the node the host made for `part`.
    pub fn set_node(&self, part: Part, node: Nid) {
        self.nodes[part.index()].set(Some(node));
    }

    fn surface(&self, part: Part) -> Option<SurfaceId> {
        self.ids[part.index()].get()
    }

    /// The node of `part`, once it exists.
    pub fn node(&self, part: Part) -> Option<Nid> {
        self.nodes[part.index()].get()
    }
}

/// Where one of the small surfaces is and whether it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub visible: bool,
    pub anchor: Anchor,
    pub size: Size,
    pub margin: Margin,
    pub offset: (f64, f64),
}

impl Spot {
    const HIDDEN: Spot = Spot {
        visible: false,
        anchor: Anchor::CENTRE,
        size: Size {
            width: 1,
            height: 1,
        },
        margin: Margin {
            top: 0,
            right: 0,
            bottom: 0,
            left: 0,
        },
        offset: (0.0, 0.0),
    };

    /// The surface's rectangle on an output of `screen`, with its offset.
    pub fn rect(&self, screen: Screen) -> Rect {
        let output = Rect::new(0.0, 0.0, screen.width, screen.height);
        let placed = bingux_shell_host::place::place(self.anchor, self.size, self.margin, output);
        Rect::new(
            placed.x + self.offset.0,
            placed.y + self.offset.1,
            placed.width,
            placed.height,
        )
    }
}

/// Where everything is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub edge: Edge,
    pub panel: Spot,
    /// The margin of the frame that clips the panel.
    pub clip: Margin,
    /// The room the panel reserves along its edge, in logical pixels.
    pub zone: u32,
    pub sensor: Spot,
    pub grab: Spot,
    pub pill: Spot,
    pub pill_opacity: f64,
    pub corners: [Spot; 2],
    /// The outline outside the panel's edge.
    pub line: Spot,
    pub corner_opacity: f64,
    pub insets: Insets,
    pub corner: u32,
}

/// What the sidebar tells the rest of the shell.
pub trait Notify {
    /// The insets the sidebar leaves the other surfaces changed (`bingux.sidebar.inset`).
    fn insets(&self, connector: &str, insets: Insets, corner: u32);
    /// A panel was shown for the first time while the sidebar was open, so its body is made from now on: the place to start what
    /// the panel reads.
    fn loaded(&self, _panel: Panel) {}
    /// The panel's rows are no longer under the pointer: the sidebar closed or another panel came.
    fn rows_gone(&self) {}
    /// The sidebar opened or hid: the shortcut that closes it is claimed only while it is open.
    fn opened(&self, _open: bool) {}
}

/// What the sidebar asks of the cards that hang from it.
pub trait Cards {
    /// Opens the content menu under `anchor` (the picker, in global logical pixels), or closes it when it is open. Says whether it is
    /// open now.
    fn toggle_menu(&self, anchor: Rect, output: Rect) -> bool;
    /// Closes the content menu.
    fn close_menu(&self);
}

/// The sidebar.
pub struct Core {
    handle: Option<Handle>,
    pub parts: Rc<Parts>,
    pub prefs: Prefs,
    pub saved: Saved,
    screen: Screen,
    connector: String,
    /// The output's top left in global logical pixels.
    origin: (f64, f64),
    pub opened: bool,
    reveal: Tween,
    focus_until: Option<Instant>,
    pub gesture: Gesture,
    pub fullscreen: bool,
    pub suspended: bool,
    reduced: bool,
    flat: bool,
    /// The edge was changed while open: it opens again on the next turn (`syncEdge`).
    reopen: bool,
    applied: Option<Plan>,
    pill_art: art::Slot,
    corner_art: [art::Slot; 2],
    line_art: art::Slot,
    palette: Palette,
    accent: [u8; 3],
    pub face: Shared<Face>,
    store: Rc<Store>,
    /// The Tasks panel's list, which its tree reads, and the file's text it is written over.
    pub tasks: Shared<crate::tasks::Tasks>,
    tasks_ini: crate::ini::Ini,
    notify: Rc<dyn Notify>,
    cards: Option<Rc<dyn Cards>>,
    /// Counts the opens that want the panel's keyboard: a panel focuses its first control when it changes.
    focus_stamp: u64,
    /// The picker's box, in global logical pixels, when the panel last told it.
    picker: Option<Rect>,
    /// Whether the saved open state was looked at, which happens once, when the output is first known.
    restored: bool,
    /// The last key the panel heard, with the modifiers held, for `sidebar::status`.
    last_key: String,
}

/// The slots the sidebar's drawn surfaces read their pictures from.
pub struct Slots {
    pub pill: art::Slot,
    pub corners: [art::Slot; 2],
    pub line: art::Slot,
}

/// Everything the controller needs from outside.
pub struct Setup {
    pub prefs: Prefs,
    pub saved: Saved,
    pub reduced: bool,
    pub store: Rc<Store>,
    /// The tasks and the file they were read from.
    pub tasks: (crate::tasks::Tasks, crate::ini::Ini),
    pub notify: Rc<dyn Notify>,
    pub now: Instant,
}

impl Core {
    /// A sidebar, closed, on an output of 1280 by 800 until the host says which.
    pub fn new(setup: Setup) -> Self {
        let Setup {
            prefs,
            saved,
            reduced,
            store,
            tasks: (tasks, tasks_ini),
            notify,
            now,
        } = setup;
        let screen = Screen {
            width: 1280.0,
            height: 800.0,
        };
        let accent = [0x62, 0x9f, 0xea];
        let face = Shared::new(Face {
            content: None,
            ..Face::default()
        });
        let core = Self {
            handle: None,
            parts: Rc::new(Parts::default()),
            prefs,
            saved,
            screen,
            connector: String::new(),
            origin: (0.0, 0.0),
            opened: false,
            reveal: Tween::at(0.0, now),
            focus_until: None,
            gesture: Gesture::new(now, reduced),
            fullscreen: false,
            suspended: false,
            reduced,
            flat: false,
            reopen: false,
            applied: None,
            pill_art: art::slot(),
            corner_art: [art::slot(), art::slot()],
            line_art: art::slot(),
            palette: Palette::new(false, accent),
            accent,
            face,
            store,
            tasks: Shared::new(tasks),
            tasks_ini,
            notify,
            cards: None,
            focus_stamp: 0,
            picker: None,
            restored: false,
            last_key: String::new(),
        };
        core.publish();
        core
    }

    // ---- wiring ---------------------------------------------------------------------------------------------------

    /// Tells the controller which host handle and cards to use.
    pub fn attach(&mut self, handle: Handle, cards: Rc<dyn Cards>) {
        self.handle = Some(handle);
        self.cards = Some(cards);
    }

    /// The pictures of the pill, the corners and the outline, for their surfaces' contents.
    pub fn slots(&self) -> Slots {
        Slots {
            pill: Rc::clone(&self.pill_art),
            corners: [
                Rc::clone(&self.corner_art[0]),
                Rc::clone(&self.corner_art[1]),
            ],
            line: Rc::clone(&self.line_art),
        }
    }

    /// The output the sidebar is on changed (or was found): its size and place.
    pub fn output(&mut self, connector: &str, rect: Rect, flat: bool, now: Instant) {
        self.connector = connector.to_owned();
        self.origin = (rect.x, rect.y);
        self.screen = Screen {
            width: rect.width,
            height: rect.height,
        };
        if self.flat != flat {
            self.flat = flat;
            self.palette = Palette::new(flat, self.accent);
        }
        self.publish();
        self.apply(now);
        if !self.restored {
            self.restored = true;
            self.restore(now);
        }
    }

    /// It opens again as it was left: `wasOpen`, with `desktop.sidebar` on and no full-screen window (`:426-432`). It is out at
    /// once: there is nothing to slide in from.
    fn restore(&mut self, now: Instant) {
        if self.saved.was_open && self.prefs.enabled && !self.fullscreen {
            self.open(now);
            self.reveal.set(1.0, now);
            self.apply(now);
        }
    }

    /// The insets the other surfaces keep clear of now, with the corner join's size, and the output's connector.
    pub fn current_insets(&self) -> Option<(&str, Insets, u32)> {
        self.applied
            .map(|plan| (self.connector.as_str(), plan.insets, plan.corner))
    }

    /// Tells the other surfaces the insets again (a plugin that started late asked).
    pub fn send_insets(&self) {
        if let Some((connector, insets, corner)) = self.current_insets() {
            self.notify.insets(connector, insets, corner);
        }
    }

    /// The output the sidebar is on, in global logical pixels.
    pub fn output_box(&self) -> Rect {
        Rect::new(
            self.origin.0,
            self.origin.1,
            self.screen.width,
            self.screen.height,
        )
    }

    /// Whether the renderer draws no blur, found out when the panel is first sized.
    pub fn set_flat(&mut self, flat: bool, now: Instant) {
        if self.flat != flat {
            self.flat = flat;
            self.palette = Palette::new(flat, self.accent);
            self.applied = None;
            self.publish();
            self.apply(now);
        }
    }

    /// The accent changed (the follower of the desktop's appearance).
    pub fn set_accent(&mut self, accent: [u8; 3]) {
        if self.accent != accent {
            self.accent = accent;
            self.palette = Palette::new(self.flat, accent);
            self.applied = None;
        }
    }

    /// Whether the renderer draws no blur.
    pub fn flat(&self) -> bool {
        self.flat
    }

    // ---- state ----------------------------------------------------------------------------------------------------

    /// The edge the sidebar is on: the preferences', else the one it saved (`edge`, `:413`).
    pub fn edge(&self) -> Edge {
        self.prefs.edge.unwrap_or(self.saved.edge)
    }

    /// The panels the picker offers.
    pub fn panels(&self) -> &[Panel] {
        &self.prefs.panels
    }

    /// The panel on show (`contentType`): the saved one if the layout has it, else the first the layout has.
    pub fn content(&self) -> Option<Panel> {
        let panels = self.panels();
        if panels.contains(&self.saved.content) {
            Some(self.saved.content)
        } else {
            panels.first().copied()
        }
    }

    fn world(&self, now: Instant) -> World {
        World {
            edge: self.edge(),
            screen: self.screen,
            dock: self.prefs.dock,
            opened: self.opened,
            extent: self.extent(),
            reveal: self.reveal.value(now),
            panel_visible: self.panel_visible(now),
            fullscreen: self.fullscreen,
            detached: self.saved.detached,
            suspended: self.suspended,
            enabled: self.prefs.enabled,
            saved: self.saved.fractions,
        }
    }

    /// `panel.extent`.
    pub fn extent(&self) -> f64 {
        self.screen
            .extent(self.edge(), self.saved.fractions, self.gesture.drag())
    }

    /// `panel.visible`: the panel's window exists while it is open, dragged or sliding.
    pub fn panel_visible(&self, now: Instant) -> bool {
        !self.saved.detached
            && (self.opened
                || self.gesture.dragging()
                || self.reveal.running(now)
                || self.reveal.value(now) > 0.0)
    }

    /// How far out the panel is, 0 to 1.
    pub fn reveal(&self, now: Instant) -> f64 {
        self.reveal.value(now)
    }

    fn animate_to(&mut self, value: f64, now: Instant) {
        let duration = if self.reduced { Duration::ZERO } else { SLIDE };
        self.reveal.go(value, duration, Curve::OutCubic, now);
    }

    fn remember_open(&mut self, open: bool) {
        self.saved.was_open = open;
        self.save();
    }

    /// Writes the face the tree reads and asks for the turn that draws it, which nothing else may ask for.
    fn write_face(&self, face: Face) -> bool {
        let changed = self.face.set(face);
        if changed && let (Some(handle), Some(node)) = (&self.handle, self.parts.node(Part::Panel))
        {
            handle.repaint(node);
        }
        changed
    }

    fn save(&self) {
        // The saved state keeps the keys it does not know; its text is the file's.
        self.store
            .write(saved::file(), crate::ini::Ini::parse(&self.saved.render()));
    }

    fn publish(&self) {
        self.write_face(Face {
            content: self.content(),
            panels: self.prefs.panels.clone(),
            loaded: self.face.get().loaded,
            edge: self.edge(),
            menu_open: self.face.get().menu_open,
            flat: self.flat,
            focus_stamp: self.focus_stamp,
            corner: self.applied.map_or(0, |plan| plan.corner),
            extent: self.extent(),
        });
    }

    /// The panel's content is made the first time it is shown while the sidebar is open and kept (`RetainedPanel`).
    fn load_shown(&mut self, now: Instant) {
        let Some(panel) = self.content() else {
            return;
        };
        let wanted = self.opened || self.gesture.dragging() || self.reveal.running(now);
        if wanted && !self.face.get().loaded.contains(&panel) {
            let mut face = self.face.get();
            face.loaded.push(panel);
            self.write_face(face);
            self.notify.loaded(panel);
        }
    }

    // ---- verbs ----------------------------------------------------------------------------------------------------

    /// `open()`.
    pub fn open(&mut self, now: Instant) {
        if !self.prefs.enabled {
            return;
        }
        self.gesture.handle_visible = false;
        self.focus_until = Some(now + FOCUS_GRAB);
        self.opened = true;
        self.notify.opened(true);
        self.remember_open(true);
        self.animate_to(1.0, now);
        self.focus_stamp += 1;
        self.publish();
        self.load_shown(now);
        self.apply(now);
    }

    /// `hide()`.
    pub fn hide(&mut self, now: Instant) {
        if !self.opened {
            return;
        }
        self.notify.rows_gone();
        self.close_menu();
        self.focus_until = None;
        self.animate_to(0.0, now);
        self.opened = false;
        self.notify.opened(false);
        self.remember_open(false);
        self.apply(now);
    }

    /// `toggle()`.
    pub fn toggle(&mut self, now: Instant) {
        if self.opened {
            self.hide(now);
        } else {
            self.open(now);
        }
    }

    /// `selectContent`.
    pub fn select(&mut self, panel: Panel, now: Instant) {
        if !self.panels().contains(&panel) {
            return;
        }
        self.notify.rows_gone();
        self.saved.content = panel;
        self.save();
        self.publish();
        if self.opened {
            self.focus_stamp += 1;
            self.publish();
        }
        self.load_shown(now);
    }

    /// `setEdge` and `syncEdge`: the sidebar closes at once and opens again on the next turn if it was open.
    pub fn set_edge(&mut self, edge: Edge, now: Instant) {
        self.close_menu();
        let was_open = self.opened;
        self.reveal.set(0.0, now);
        self.opened = false;
        self.notify.opened(false);
        self.gesture.panel_hidden();
        if self.saved.detached {
            self.saved.detached = false;
        }
        self.saved.edge = edge;
        self.save();
        if self.prefs.edge.is_some() {
            self.store.preference("desktop.sidebar_edge", edge.name());
            self.prefs.edge = Some(edge);
        }
        self.reopen = was_open;
        self.publish();
        self.apply(now);
    }

    /// The preferences were read again.
    pub fn preferences(&mut self, prefs: Prefs, now: Instant) {
        if prefs == self.prefs {
            return;
        }
        let edge_before = self.edge();
        let was_enabled = self.prefs.enabled;
        self.prefs = prefs;
        if was_enabled && !self.prefs.enabled {
            self.hide(now);
        }
        if self.edge() != edge_before {
            let edge = self.edge();
            // The saved edge follows the preference as `onDataChanged` follows it.
            self.saved.edge = edge;
            self.set_edge_follow(edge, now);
        }
        self.publish();
        self.apply(now);
    }

    fn set_edge_follow(&mut self, edge: Edge, now: Instant) {
        let was_open = self.opened;
        self.close_menu();
        self.reveal.set(0.0, now);
        self.opened = false;
        self.notify.opened(false);
        self.saved.edge = edge;
        self.save();
        self.reopen = was_open;
    }

    /// A fullscreen window came up or went on the sidebar's output (`fullscreenWindow`).
    pub fn set_fullscreen(&mut self, fullscreen: bool, now: Instant) {
        if self.fullscreen == fullscreen {
            return;
        }
        self.fullscreen = fullscreen;
        if fullscreen && !self.saved.detached {
            self.gesture.fullscreen_began();
            self.hide(now);
        }
        self.apply(now);
    }

    /// A full-screen selector took the input or gave it back (`inputSuspended`).
    pub fn set_suspended(&mut self, suspended: bool, now: Instant) {
        self.suspended = suspended;
        self.apply(now);
    }

    /// `status()`: what the session tests read (`:612-646`).
    pub fn status(&self, now: Instant) -> serde_json::Value {
        let world = self.world(now);
        let edge = self.edge();
        let extent = self.extent();
        let reveal = self.reveal.value(now);
        let panel = panel_rect(edge, self.screen, extent);
        let (width, height) = if edge == Edge::Top {
            (self.screen.width, self.screen.height - BAR_HEIGHT)
        } else {
            (self.screen.width, self.screen.height)
        };
        let sensor_visible = world.sensor_visible(self.gesture.gesture_active());
        serde_json::json!({
            "open": self.opened,
            "detached": self.saved.detached,
            "sensorVisible": sensor_visible,
            "sensorHovered": self.gesture.sensor_hovered(),
            "sensorWidth": self.applied.map_or(0, |plan| plan.sensor.size.width),
            "sensorHeight": self.applied.map_or(0, |plan| plan.sensor.size.height),
            "pointerPosition": self.gesture.pointer_position,
            "handleHovered": self.gesture.pill_hovered(),
            "suspended": self.suspended,
            "fullscreen": self.fullscreen,
            "reveal": reveal,
            "dragging": self.gesture.dragging(),
            "hinting": self.gesture.hinting(now),
            "pillVisible": self.gesture.pill_window_visible(&world, now) && self.gesture.pill_allowed(&world),
            "pillHovered": self.gesture.handle_hovered(&world),
            "pillOpacity": self.gesture.pill(&world, now).opacity,
            "surfaceWidth": width,
            "surfaceHeight": height,
            "contentX": if edge == Edge::Right { width - extent } else { 0.0 },
            "contentY": if edge == Edge::Top { BAR_HEIGHT } else { 0.0 },
            "contentHeight": panel.height,
            "edge": edge.name(),
            "contentType": self.content().map_or("", Panel::id),
            "menuOpen": self.face.get().menu_open,
            "headerHeight": BAR_HEIGHT,
            "contentPadding": geometry::GAP,
            "lastKey": self.last_key,
            "cornerSize": self.applied.map_or(0, |plan| plan.corner),
            // What the pill and the joins are painted in: the desktop's accent as the panel's root follows it.
            "accent": format!("#{:02x}{:02x}{:02x}", self.accent[0], self.accent[1], self.accent[2]),
        })
    }

    // ---- the menu ---------------------------------------------------------------------------------------------------

    /// The picker was pressed; `anchor` is its box in the panel's own pixels.
    pub fn toggle_menu(&mut self, anchor: Rect, now: Instant) {
        let edge = self.edge();
        let extent = self.extent();
        let rect = panel_rect(edge, self.screen, extent);
        let (dx, dy) = slide(edge, extent, self.reveal.value(now));
        let global = Rect::new(
            self.origin.0 + rect.x + dx + anchor.x,
            self.origin.1 + rect.y + dy + anchor.y,
            anchor.width,
            anchor.height,
        );
        self.picker = Some(global);
        let output = Rect::new(
            self.origin.0,
            self.origin.1,
            self.screen.width,
            self.screen.height,
        );
        if let Some(cards) = self.cards.clone() {
            let open = cards.toggle_menu(global, output);
            self.menu_changed(open);
        }
    }

    /// The content menu opened or closed (from the card's own life).
    pub fn menu_changed(&mut self, open: bool) {
        let mut face = self.face.get();
        face.menu_open = open;
        self.write_face(face);
    }

    /// Changes the Tasks panel's list and keeps it (`SidebarTasks.qml`): the file is written off the plugin's thread.
    pub fn change_tasks(&mut self, change: impl FnOnce(&mut crate::tasks::Tasks)) {
        let mut tasks = self.tasks.get();
        change(&mut tasks);
        if self.tasks.set(tasks.clone()) {
            self.store
                .write(crate::tasks::file(), tasks.to_ini(self.tasks_ini.clone()));
            if let (Some(handle), Some(node)) = (&self.handle, self.parts.node(Part::Panel)) {
                handle.repaint(node);
            }
        }
    }

    /// Records the last key the panel heard.
    pub fn note_key(&mut self, key: String) {
        self.last_key = key;
    }

    /// Closes the content menu.
    pub fn close_menu(&mut self) {
        if let Some(cards) = self.cards.clone() {
            cards.close_menu();
            self.menu_changed(false);
        }
    }

    // ---- the pointer ------------------------------------------------------------------------------------------------

    /// Where a part's top left is, in the output's own pixels.
    fn origin_of(&self, part: Part) -> (f64, f64) {
        let Some(plan) = self.applied else {
            return (0.0, 0.0);
        };
        let spot = match part {
            Part::Sensor => plan.sensor,
            Part::Grab => plan.grab,
            _ => return (0.0, 0.0),
        };
        let rect = spot.rect(self.screen);
        (rect.x, rect.y)
    }

    /// The pointer on the sensor or the grab surface.
    pub fn pointer(&mut self, part: Part, input: &Input, now: Instant) {
        let area = if part == Part::Grab {
            Area::Pill
        } else {
            Area::Sensor
        };
        let (ox, oy) = self.origin_of(part);
        let edge = self.edge();
        let cross = |x: f64, y: f64| if edge == Edge::Top { x } else { y };
        let world = self.world(now);
        match input {
            Input::PointerEnter { x, y } => {
                let (x, y) = (ox + x, oy + y);
                self.gesture.entered(area, cross(x, y), now);
            }
            Input::PointerLeave => self.gesture.exited(area, now),
            Input::PointerMove { x, y } => {
                let (x, y) = (ox + x, oy + y);
                if self.gesture.gesture_active() {
                    if self.gesture.moved((x, y), &world, now) {
                        self.follow_drag(now);
                    }
                } else {
                    self.gesture.hovered(area, cross(x, y), now);
                }
            }
            Input::PointerButton {
                x,
                y,
                button: bingux_shell_host::Button::Left,
                pressed,
            } => {
                let (x, y) = (ox + x, oy + y);
                if *pressed {
                    let sensor_offset = self.sensor_input_offset(now);
                    self.reveal.set(self.reveal.value(now), now);
                    let taken =
                        self.gesture
                            .pressed(area, (x, y), cross(x, y), &world, sensor_offset, now);
                    if taken
                        && let (Some(handle), Some(node)) = (&self.handle, self.parts.node(part))
                    {
                        handle.grab_pointer(node);
                    }
                } else {
                    let finish = self.gesture.released((x, y), &world, now);
                    if let Some(handle) = &self.handle {
                        handle.release_pointer();
                    }
                    self.finish(finish, now);
                }
            }
            _ => {}
        }
        self.advance(now);
    }

    /// `panel.reveal = dragExtent / panel.extent`.
    fn follow_drag(&mut self, now: Instant) {
        let extent = self.extent();
        if let Some(drag) = self.gesture.drag() {
            self.reveal
                .set(if extent > 0.0 { drag / extent } else { 0.0 }, now);
        }
        self.load_shown(now);
    }

    fn finish(&mut self, finish: Finish, now: Instant) {
        match finish {
            Finish::Nothing => {}
            Finish::Open {
                width_fraction,
                height_fraction,
            } => {
                if let Some(width) = width_fraction {
                    self.saved.fractions.width = width;
                }
                if let Some(height) = height_fraction {
                    self.saved.fractions.height = height;
                }
                self.open(now);
            }
            Finish::Close => {
                self.animate_to(0.0, now);
                self.opened = false;
                self.notify.opened(false);
                self.remember_open(false);
                self.focus_until = None;
            }
        }
    }

    // ---- time -------------------------------------------------------------------------------------------------------

    fn sensor_input_offset(&self, now: Instant) -> f64 {
        if let Some(press) = self.gesture.phase().press() {
            press.sensor_offset
        } else if self.opened {
            self.world(now).handle_offset()
        } else {
            0.0
        }
    }

    /// Runs what is due and writes what moved. Call it on every turn the sidebar's driver is asked for.
    pub fn advance(&mut self, now: Instant) {
        let world = self.world(now);
        self.gesture.advance(&world, now);
        if self.focus_until.is_some_and(|until| until <= now) {
            self.focus_until = None;
        }
        if !self.panel_visible(now) {
            self.gesture.panel_hidden();
        }
        if self.reopen && !self.opened {
            self.reopen = false;
            self.open(now);
        }
        self.load_shown(now);
        self.apply(now);
    }

    /// When the sidebar next needs a turn without anything arriving.
    pub fn next_due(&self, now: Instant) -> Option<Instant> {
        let mut due = self.gesture.next_due(now);
        let mut sooner = |at: Option<Instant>| {
            if let Some(at) = at {
                due = Some(due.map_or(at, |current| current.min(at)));
            }
        };
        sooner(self.reveal.due(now));
        sooner(self.focus_until);
        sooner(self.reopen.then_some(now));
        due
    }

    /// Whether the panel asks for the keyboard (`WlrKeyboardFocus.Exclusive` while `focusRequested`).
    pub fn wants_keyboard(&self) -> bool {
        // `WlrKeyboardFocus.Exclusive` for 150 ms after it opens, then `OnDemand`: the panel keeps asking while it is open, which
        // gives it the keyboard when it opens and again when it is pressed, and leaves a window the user went to alone.
        self.opened && !self.suspended
    }

    // ---- the plan -----------------------------------------------------------------------------------------------------

    /// Where everything is now.
    pub fn plan(&self, now: Instant) -> Plan {
        let edge = self.edge();
        let screen = self.screen;
        let extent = self.extent();
        let reveal = self.reveal.value(now);
        let world = self.world(now);
        let visible = self.panel_visible(now);
        let shown = extent * reveal;
        let corner = corner_size(self.fullscreen, shown, screen.maximum_extent(edge)) as u32;
        let insets = Insets::of(edge, visible, shown);
        let (dx, dy) = slide(edge, extent, reveal);

        let panel = match edge {
            Edge::Right => Spot {
                visible,
                anchor: Anchor {
                    top: true,
                    bottom: true,
                    right: true,
                    left: false,
                },
                size: Size {
                    width: extent as u32,
                    height: 0,
                },
                margin: Margin::default(),
                offset: (dx, dy),
            },
            Edge::Left => Spot {
                visible,
                anchor: Anchor {
                    top: true,
                    bottom: true,
                    left: true,
                    right: false,
                },
                size: Size {
                    width: extent as u32,
                    height: 0,
                },
                margin: Margin::default(),
                offset: (dx, dy),
            },
            Edge::Top => Spot {
                visible,
                anchor: Anchor {
                    top: true,
                    left: true,
                    right: true,
                    bottom: false,
                },
                size: Size {
                    width: 0,
                    height: extent as u32,
                },
                margin: Margin {
                    top: BAR_HEIGHT as u32,
                    ..Margin::default()
                },
                offset: (dx, dy),
            },
        };
        let clip = Margin {
            top: if edge == Edge::Top {
                BAR_HEIGHT as u32
            } else {
                0
            },
            ..Margin::default()
        };
        let zone = if visible && !self.fullscreen {
            revealed(extent, reveal) as u32
        } else {
            0
        };

        let range = screen.handle_range(edge);
        let along = (range.1 - range.0).max(0.0) as u32;
        let active = self.gesture.gesture_active();
        let started_open = self
            .gesture
            .phase()
            .press()
            .is_some_and(|press| press.started_open);
        let strip = sensor_width(
            if active { started_open } else { self.opened },
            self.fullscreen,
        );
        let input_offset = self.sensor_input_offset(now);
        let sensor = if world.sensor_visible(active) {
            match edge {
                Edge::Right => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        right: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: strip as u32,
                        height: along,
                    },
                    margin: Margin {
                        top: range.0 as u32,
                        ..Margin::default()
                    },
                    offset: (-input_offset, 0.0),
                },
                Edge::Left => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: strip as u32,
                        height: along,
                    },
                    margin: Margin {
                        top: range.0 as u32,
                        ..Margin::default()
                    },
                    offset: (input_offset, 0.0),
                },
                Edge::Top => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: along,
                        height: strip as u32,
                    },
                    margin: Margin {
                        left: range.0 as u32,
                        ..Margin::default()
                    },
                    offset: (0.0, input_offset),
                },
            }
        } else {
            Spot::HIDDEN
        };

        let pill = self.gesture.pill(&world, now);
        let pill_window = self.gesture.pill_window_visible(&world, now);
        let live_offset = world.handle_offset();
        let pill_at = pill_start(self.gesture.animated_position(now), range);
        let (pill_w, pill_h) = pill_size(edge);
        let art_visible = (pill_window && !active) || self.gesture.grip_visible(&world, now);
        let hidden = PILL_SLIDE * pill.hidden;
        let pill_spot = if art_visible {
            match edge {
                Edge::Right => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        right: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: pill_w as u32,
                        height: pill_h as u32,
                    },
                    margin: Margin::default(),
                    offset: (-live_offset + hidden, pill_at),
                },
                Edge::Left => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: pill_w as u32,
                        height: pill_h as u32,
                    },
                    margin: Margin::default(),
                    offset: (live_offset - hidden, pill_at),
                },
                Edge::Top => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: pill_w as u32,
                        height: pill_h as u32,
                    },
                    margin: Margin::default(),
                    offset: (pill_at, live_offset - hidden),
                },
            }
        } else {
            Spot::HIDDEN
        };

        let grab_across = (PILL_THICKNESS - strip).max(0.0) as u32;
        let grab_at = pill_start(self.gesture.capture_position(now), range);
        let grab_offset = self
            .gesture
            .phase()
            .press()
            .map_or(live_offset, |press| press.handle_offset);
        let grab = if pill_window && grab_across > 0 {
            match edge {
                Edge::Right => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        right: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: grab_across,
                        height: pill_h as u32,
                    },
                    margin: Margin::default(),
                    offset: (-grab_offset - strip, grab_at),
                },
                Edge::Left => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: grab_across,
                        height: pill_h as u32,
                    },
                    margin: Margin::default(),
                    offset: (grab_offset + strip, grab_at),
                },
                Edge::Top => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        ..Anchor::default()
                    },
                    size: Size {
                        width: pill_w as u32,
                        height: grab_across,
                    },
                    margin: Margin::default(),
                    offset: (grab_at, grab_offset + strip),
                },
            }
        } else {
            Spot::HIDDEN
        };

        let corner_shown = visible && corner > 0 && !self.saved.detached;
        let side = (corner + 1).max(1);
        let corner_spot = |right: bool| {
            let on = corner_shown
                && (edge == Edge::Top || edge == if right { Edge::Right } else { Edge::Left });
            if !on {
                return Spot::HIDDEN;
            }
            let top = (BAR_HEIGHT as u32 + insets.top).saturating_sub(1);
            Spot {
                visible: true,
                anchor: Anchor {
                    top: true,
                    left: !right,
                    right,
                    bottom: false,
                },
                size: Size {
                    width: side,
                    height: side,
                },
                margin: Margin {
                    top,
                    left: if right {
                        0
                    } else {
                        insets.left.saturating_sub(1)
                    },
                    right: if right {
                        insets.right.saturating_sub(1)
                    } else {
                        0
                    },
                    bottom: 0,
                },
                offset: (0.0, 0.0),
            }
        };

        // The 1 px outline beyond the panel's edge: it starts below the bar and the corner join (`:705-715`), and slides with the panel.
        let line_top = if self.fullscreen {
            0
        } else {
            BAR_HEIGHT as u32 + corner
        };
        let line = if visible && !self.saved.detached {
            match edge {
                Edge::Right => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        bottom: true,
                        right: true,
                        left: false,
                    },
                    size: Size {
                        width: 1,
                        height: 0,
                    },
                    margin: Margin {
                        top: line_top,
                        right: extent as u32,
                        ..Margin::default()
                    },
                    offset: (dx, dy),
                },
                Edge::Left => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        bottom: true,
                        left: true,
                        right: false,
                    },
                    size: Size {
                        width: 1,
                        height: 0,
                    },
                    margin: Margin {
                        top: line_top,
                        left: extent as u32,
                        ..Margin::default()
                    },
                    offset: (dx, dy),
                },
                Edge::Top => Spot {
                    visible: true,
                    anchor: Anchor {
                        top: true,
                        left: true,
                        right: true,
                        bottom: false,
                    },
                    size: Size {
                        width: 0,
                        height: 1,
                    },
                    margin: Margin {
                        top: BAR_HEIGHT as u32 + extent as u32,
                        left: corner,
                        right: corner,
                        bottom: 0,
                    },
                    offset: (dx, dy),
                },
            }
        } else {
            Spot::HIDDEN
        };

        Plan {
            edge,
            panel,
            clip,
            zone,
            sensor,
            grab,
            pill: pill_spot,
            pill_opacity: pill.opacity,
            corners: [corner_spot(false), corner_spot(true)],
            line,
            corner_opacity: reveal,
            insets,
            corner,
        }
    }

    /// Writes to the host what the plan changed since the last one.
    pub fn apply(&mut self, now: Instant) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let plan = self.plan(now);
        let panel = panel_rect(plan.edge, self.screen, self.extent());
        self.parts
            .panel_origin
            .set((panel.x + plan.panel.offset.0, panel.y + plan.panel.offset.1));
        let before = self.applied;
        if before == Some(plan) {
            return;
        }
        self.applied = Some(plan);
        let spots: [(Part, Spot, Spot); 7] = [
            (
                Part::Panel,
                plan.panel,
                before.map_or(Spot::HIDDEN, |p| p.panel),
            ),
            (
                Part::Sensor,
                plan.sensor,
                before.map_or(Spot::HIDDEN, |p| p.sensor),
            ),
            (
                Part::Grab,
                plan.grab,
                before.map_or(Spot::HIDDEN, |p| p.grab),
            ),
            (
                Part::Pill,
                plan.pill,
                before.map_or(Spot::HIDDEN, |p| p.pill),
            ),
            (
                Part::CornerLeft,
                plan.corners[0],
                before.map_or(Spot::HIDDEN, |p| p.corners[0]),
            ),
            (
                Part::CornerRight,
                plan.corners[1],
                before.map_or(Spot::HIDDEN, |p| p.corners[1]),
            ),
            (
                Part::Line,
                plan.line,
                before.map_or(Spot::HIDDEN, |p| p.line),
            ),
        ];
        let first = before.is_none();
        let edge_changed = before.is_some_and(|p| p.edge != plan.edge);
        for (part, now_spot, was) in spots {
            let Some(surface) = self.parts.surface(part) else {
                continue;
            };
            if first || now_spot.anchor != was.anchor {
                handle.set_surface_anchor(surface, now_spot.anchor);
            }
            if first || now_spot.size != was.size || now_spot.margin != was.margin {
                handle.set_surface(surface, Some(now_spot.size), Some(now_spot.margin));
            }
            if first || now_spot.offset != was.offset {
                handle.set_surface_offset(surface, now_spot.offset);
            }
            if first || now_spot.visible != was.visible {
                handle.set_surface_visible(surface, now_spot.visible);
            }
        }
        for part in [Part::Panel, Part::Line] {
            if let Some(surface) = self.parts.surface(part)
                && (first || edge_changed || before.is_some_and(|p| p.clip != plan.clip))
            {
                handle.set_surface_clip(surface, plan.clip);
            }
        }
        if let Some(panel) = self.parts.surface(Part::Panel) {
            if first || edge_changed {
                let edge = match plan.edge {
                    Edge::Left => RoomEdge::Left,
                    Edge::Top => RoomEdge::Top,
                    Edge::Right => RoomEdge::Right,
                };
                handle.set_surface_exclusive(panel, Some(edge));
            }
            if first || before.is_some_and(|p| p.zone != plan.zone) {
                handle.set_reserved(panel, Some(plan.zone));
            }
        }
        if before.map(|p| p.pill_opacity) != Some(plan.pill_opacity)
            && let Some(node) = self.parts.node(Part::Pill)
        {
            handle.set_number(node, "opacity", plan.pill_opacity);
        }
        if before.map(|p| p.corner_opacity) != Some(plan.corner_opacity) {
            for part in [Part::CornerLeft, Part::CornerRight] {
                if let Some(node) = self.parts.node(part) {
                    handle.set_number(node, "opacity", plan.corner_opacity);
                }
            }
        }
        self.paint_art(now, &plan);
        if before.map(|p| p.corner) != Some(plan.corner) {
            self.publish();
        }
        if before.map(|p| (p.insets, p.corner)) != Some((plan.insets, plan.corner)) {
            self.notify
                .insets(&self.connector, plan.insets, plan.corner);
        }
    }

    /// Puts the pill's and the corners' pictures in their slots and asks for a paint when one changed.
    fn paint_art(&mut self, now: Instant, plan: &Plan) {
        let world = self.world(now);
        let look = self.gesture.pill(&world, now);
        let ink = if look.accent {
            self.palette.accent
        } else {
            self.palette.muted
        };
        let pill = Art::Pill(PillArt {
            horizontal: plan.edge == Edge::Top,
            left: plan.edge == Edge::Left,
            thickness: look.thickness,
            length: look.length,
            scale: look.scale,
            ink,
            opacity: look.ink_opacity,
        });
        let corners = [
            Art::Corner(CornerArt {
                mirrored: false,
                palette: self.palette,
            }),
            Art::Corner(CornerArt {
                mirrored: true,
                palette: self.palette,
            }),
        ];
        let line = Art::Line(self.palette.outer);
        let writes: [(&art::Slot, Art, Part); 4] = [
            (&self.pill_art, pill, Part::Pill),
            (&self.corner_art[0], corners[0], Part::CornerLeft),
            (&self.corner_art[1], corners[1], Part::CornerRight),
            (&self.line_art, line, Part::Line),
        ];
        for (slot, art, part) in writes {
            if slot.get() != art {
                slot.set(art);
                if let (Some(handle), Some(node)) = (&self.handle, self.parts.node(part)) {
                    handle.repaint(node);
                }
            }
        }
    }

    /// Whether a press is held (`gestureActive`), for the contents that ask.
    pub fn gesture_phase(&self) -> Phase {
        self.gesture.phase()
    }

    /// The fractions of the saved sizes.
    pub fn fractions(&self) -> Fractions {
        self.saved.fractions
    }

    /// The label of the pill (`Accessible.name`).
    pub fn pill_label(&self) -> &'static str {
        if self.opened {
            "Resize sidebar"
        } else {
            "Open sidebar"
        }
    }
}
