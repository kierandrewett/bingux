//! The dock's pointer: hover, click, wheel and drag (`Dock.qml:2341-2462, 848-966, 1837-1935`).
//!
//! Positions are in the surface's own pixels, from its top left. The surface's input reaches `y` below its bottom edge too (the gap
//! under it up to the output's edge), and while a tile is dragged the pointer is held by the host, so a position can lie anywhere,
//! above the surface included.

use std::time::{Duration, Instant};

use bingux_shell_host::Curve;
use bingux_ui::wheel::WheelStep;

use crate::dock::{Dock, MENU_PREPARE};
use crate::effects::{Effect, FolderCard, Intent, Place};
use crate::folders;
use crate::layout::{self, DRAG_THRESHOLD};
use crate::motion::{Animated, sooner};

/// The wheel over the dock scrolls a row that overflows by `angleDelta`, 120 px a notch, a touchpad's delta as it is
/// (`Dock.qml:2019`, `:2445`).
const DOCK_WHEEL: WheelStep = WheelStep::pixels(120.0);

/// A button of the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// Where the pointer is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Pointer {
    #[default]
    Outside,
    Inside {
        x: f64,
        y: f64,
        /// The tile under it.
        tile: Option<String>,
    },
}

impl Pointer {
    pub fn tile(&self) -> Option<&str> {
        match self {
            Self::Inside { tile, .. } => tile.as_deref(),
            Self::Outside => None,
        }
    }
}

/// A button held on a tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub tile: String,
    pub button: Button,
    /// Where it went down.
    pub start: (f64, f64),
    /// The pointer has moved far enough that this is a drag and not a click.
    pub moved: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Hold {
    #[default]
    None,
    Pressed(Press),
}

impl Hold {
    pub fn is_pressed(&self, tile: &str) -> bool {
        matches!(self, Self::Pressed(press) if press.tile == tile)
    }
}

/// How long the pointer rests over another app before the drag makes a folder or opens one (`folderHoverDelay`).
const FOLDER_HOVER: Duration = Duration::from_millis(420);
/// How long the tiles wait before they make room at a new slot, so one does not slide from under a pointer on its way to the middle
/// of it (`previewDelay`).
const PREVIEW_DELAY: Duration = Duration::from_millis(160);
/// How a drop onto a tile pulses its ring: a leg of 170 ms each way.
const PULSE_LEG_MS: f64 = 170.0;
const SETTLE_MS: u64 = 180;
const LIFT_MS: u64 = 115;

/// A drag that is in the air.
#[derive(Clone, Debug)]
pub struct Active {
    pub id: String,
    /// How far the tile has been moved along the row.
    pub offset: f64,
    /// The slot a release would put it in, and the slot the others have made room at (it follows after a pause).
    pub drop_index: Option<usize>,
    pub preview: Option<usize>,
    /// The pointer and the dragged tile's centre on the output.
    pub pointer: (f64, f64),
    pub rail: (f64, f64),
    pub lift: Animated,
    /// The app the pointer is over, and since when; whether the hover is long enough to open a folder.
    pub hover: Option<(String, Instant)>,
    pub hover_ready: bool,
    pub preview_due: Option<Instant>,
    /// The folder the drop would go into, and where in it.
    pub drop_folder: Option<(String, Option<usize>)>,
}

/// A released tile on its way to its slot.
#[derive(Clone, Debug)]
pub struct Settling {
    pub id: String,
    pub target: usize,
    pub offset: Animated,
    pub drop_pinned: bool,
}

/// The state of the drag.
#[derive(Clone, Debug, Default)]
pub enum Drag {
    #[default]
    Idle,
    Active(Box<Active>),
    Settling(Box<Settling>),
}

impl Drag {
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Active(active) => Some(&active.id),
            Self::Settling(settling) => Some(&settling.id),
        }
    }

    pub fn lift(&self, now: Instant) -> f64 {
        match self {
            Self::Active(active) => active.lift.value(now),
            _ => 0.0,
        }
    }

    pub fn preview(&self) -> Option<usize> {
        match self {
            Self::Active(active) => active.preview,
            Self::Settling(settling) => Some(settling.target),
            Self::Idle => None,
        }
    }

    pub fn drop_index(&self) -> Option<usize> {
        match self {
            Self::Active(active) => active.drop_index,
            Self::Settling(settling) => Some(settling.target),
            Self::Idle => None,
        }
    }

    /// How far the dragged tile is from its slot.
    pub fn translate(&self, now: Instant) -> f64 {
        match self {
            Self::Active(active) => active.offset,
            Self::Settling(settling) => settling.offset.value(now),
            Self::Idle => 0.0,
        }
    }

    /// The app the drag is over, when it has been there long enough or is a folder.
    pub fn hover_target(&self) -> Option<&str> {
        match self {
            Self::Active(active) => active.hover.as_ref().map(|(id, _)| id.as_str()),
            _ => None,
        }
    }

    fn leg(since: Instant, now: Instant, low: f64) -> f64 {
        let elapsed = now.saturating_duration_since(since).as_secs_f64() * 1000.0;
        let phase = elapsed % (PULSE_LEG_MS * 2.0);
        if phase < PULSE_LEG_MS {
            1.0 + (low - 1.0) * (phase / PULSE_LEG_MS)
        } else {
            low + (1.0 - low) * ((phase - PULSE_LEG_MS) / PULSE_LEG_MS)
        }
    }

    /// The ring that says dropping would make a folder: 1, 0.3, 1, looping; 0 when it is not drawn.
    pub fn ring(&self, id: &str, folder: bool, now: Instant) -> f64 {
        match self {
            Self::Active(active) if !folder => active
                .hover
                .as_ref()
                .filter(|(hover, _)| hover == id)
                .map_or(0.0, |(_, since)| Self::leg(*since, now, 0.3)),
            _ => 0.0,
        }
    }

    /// A folder tile's pulse while an app is over it, or a member of an open card is dragged over it.
    pub fn folder_pulse(&self, id: &str, now: Instant, member_over: bool) -> Option<f64> {
        if member_over {
            return Some(1.0);
        }
        match self {
            Self::Active(active) => {
                let over = active
                    .hover
                    .as_ref()
                    .filter(|(hover, _)| hover == id)
                    .map(|(_, since)| *since);
                let dropping = active
                    .drop_folder
                    .as_ref()
                    .is_some_and(|(folder, _)| folder == id);
                match (over, dropping) {
                    (Some(since), _) => Some(Self::leg(since, now, 0.68)),
                    (None, true) => Some(1.0),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn running(&self, now: Instant) -> bool {
        match self {
            Self::Active(active) => active.lift.running(now) || active.hover.is_some(),
            Self::Settling(settling) => settling.offset.running(now),
            Self::Idle => false,
        }
    }

    pub fn next_wake(&self) -> Option<Instant> {
        match self {
            Self::Active(active) => {
                let hover = active
                    .hover
                    .as_ref()
                    .filter(|_| !active.hover_ready)
                    .map(|(_, since)| *since + FOLDER_HOVER);
                sooner(active.preview_due, hover)
            }
            Self::Settling(settling) => settling.offset.ends(),
            Self::Idle => None,
        }
    }
}

/// The dock's side of a folder's card: what is open and what a drag over it does.
#[derive(Clone, Debug, Default)]
pub struct FolderDock {
    open: Option<String>,
    /// The card's rectangle on the output while it is up, and the x of the folder's tile it hangs from.
    card: Option<(Place, f64)>,
    /// A member dragged out of the card is over this folder's tile.
    member_drop: Option<String>,
}

impl FolderDock {
    pub fn open_id(&self) -> Option<&str> {
        self.open.as_deref()
    }

    pub fn member_drop(&self) -> Option<&str> {
        self.member_drop.as_deref()
    }

    pub fn next_wake(&self) -> Option<Instant> {
        None
    }

    /// The card is up at `rect`, hanging from the tile at `anchor_x`.
    pub fn place_card(&mut self, rect: Option<Place>, anchor_x: f64) {
        self.card = rect.map(|rect| (rect, anchor_x));
    }

    pub fn set_member_drop(&mut self, id: Option<String>) {
        self.member_drop = id;
    }

    pub fn take_member_drop(&mut self) -> Option<String> {
        self.member_drop.take()
    }

    pub fn set_open(&mut self, id: Option<String>) {
        self.open = id;
        if self.open.is_none() {
            self.card = None;
        }
    }
}

/// The icon of a dragged app, drawn over everything while it is out of the dock's row (`folderDragOverlay`).
#[derive(Clone, Debug, PartialEq)]
pub struct DragIconView {
    pub icon: String,
    /// Its centre on the output.
    pub at: (f64, f64),
    pub size: f64,
    pub opacity: f64,
}

impl Dock {
    /// The icon that follows the pointer once the drag has been lifted out of the row: it is the tile's own place at first and the
    /// pointer's when the lift is whole. Only an app with a desktop entry has one.
    pub fn drag_icon(&self, now: Instant) -> Option<DragIconView> {
        let Drag::Active(active) = &self.drag else {
            return None;
        };
        let group = self.group(&active.id)?;
        group.entry.as_ref()?;
        let lift = active.lift.value(now);
        Some(DragIconView {
            icon: self.icon_name(group),
            at: (
                active.rail.0 + (active.pointer.0 - active.rail.0) * lift,
                active.rail.1 + (active.pointer.1 - active.rail.1) * lift,
            ),
            size: self.icon * 1.08,
            opacity: lift,
        })
    }

    /// The tile being dragged, as its icon, and where the pointer is on the output while the drag is up: a card that sits where the
    /// pointer is takes the drop (`dragPointerX`).
    pub fn dock_drag_pointer(&self) -> Option<(String, (f64, f64))> {
        let Drag::Active(active) = &self.drag else {
            return None;
        };
        let group = self.group(&active.id)?;
        group.entry.as_ref()?;
        Some((self.icon_name(group), active.pointer))
    }

    // ---- where things are --------------------------------------------------------------------------------------------

    /// The tile under a position along the row (`tileAt`): its slot, moved by whatever is making room.
    fn tile_under(&self, x: f64, y: f64, now: Instant) -> Option<String> {
        if y < 0.0 && !self.drag.is_active() {
            return None;
        }
        let metrics = self.metrics();
        let row = self.row(now);
        let along = x - metrics.item_padding() + self.scrolled(now);
        for (index, group) in self.grouper.groups.iter().enumerate() {
            let tile = self.tiles.get(&group.id)?;
            if group.exiting() || tile.entering {
                continue;
            }
            let slot = row.slots[index];
            let left = slot.x + tile.shift.value(now);
            if along >= left && along < left + slot.width {
                return Some(group.id.clone());
            }
        }
        None
    }

    fn to_output(&self, x: f64, y: f64, now: Instant) -> (f64, f64) {
        let surface = self.surface_rect(now);
        (surface.x + x, surface.y + y)
    }

    // ---- events ------------------------------------------------------------------------------------------------------

    pub fn pointer_enter(&mut self, x: f64, y: f64, now: Instant) {
        self.pointer_move(x, y, now);
    }

    pub fn pointer_leave(&mut self, now: Instant) {
        // A held pointer goes on being heard: the host keeps it for a drag.
        if self.drag.is_active() {
            return;
        }
        self.set_hover(None, now);
        self.pointer = Pointer::Outside;
    }

    fn set_hover(&mut self, tile: Option<String>, now: Instant) {
        let before = self.pointer.tile().map(str::to_owned);
        if before == tile {
            return;
        }
        if let Some(before) = &before {
            self.tips.leave(before, now);
        }
        if let Some(tile) = &tile {
            let entering = self.tiles.get(tile).is_some_and(|tile| tile.entering);
            let menu = self.menu.as_ref().is_some_and(|(id, _)| id == tile);
            self.tips
                .enter(tile, !self.drag.is_active() && !menu && !entering, now);
        }
        let (x, y) = match &self.pointer {
            Pointer::Inside { x, y, .. } => (*x, *y),
            Pointer::Outside => (0.0, 0.0),
        };
        self.pointer = Pointer::Inside { x, y, tile };
    }

    pub fn pointer_move(&mut self, x: f64, y: f64, now: Instant) {
        let under = self.tile_under(x, y, now);
        // While a button is down the tile stays the one it went down on for hover; the pointer is held by it.
        let tile = if self.drag.is_active() { None } else { under };
        self.pointer = match &self.pointer {
            Pointer::Inside { tile, .. } => Pointer::Inside {
                x,
                y,
                tile: tile.clone(),
            },
            Pointer::Outside => Pointer::Inside { x, y, tile: None },
        };
        self.set_hover(tile, now);
        if let Pointer::Inside { x: px, y: py, .. } = &mut self.pointer {
            *px = x;
            *py = y;
        }
        if let Hold::Pressed(press) = self.hold.clone()
            && press.button == Button::Left
        {
            self.move_pressed(press, x, y, now);
        }
    }

    pub fn pointer_button(&mut self, x: f64, y: f64, button: Button, pressed: bool, now: Instant) {
        self.pointer_move(x, y, now);
        if pressed {
            let Some(tile) = self.tile_under(x, y, now) else {
                return;
            };
            if matches!(self.hold, Hold::Pressed(_)) {
                return;
            }
            self.dismiss_tooltip(now);
            self.hold = Hold::Pressed(Press {
                tile,
                button,
                start: (x, y),
                moved: false,
            });
        } else {
            self.release(button, x, y, now);
        }
    }

    fn release(&mut self, button: Button, x: f64, y: f64, now: Instant) {
        let Hold::Pressed(press) = std::mem::take(&mut self.hold) else {
            return;
        };
        if press.button != button {
            self.hold = Hold::Pressed(press);
            return;
        }
        if press.moved && button == Button::Left {
            if matches!(self.drag, Drag::Active(_)) {
                self.update_drag(x, y, now);
                self.finish_drag(now);
            }
            return;
        }
        if matches!(self.drag, Drag::Active(_)) {
            self.cancel_drag(now);
        }
        // A click: the button went up on the tile it went down on.
        if self.tile_under(x, y, now).as_deref() != Some(press.tile.as_str()) {
            return;
        }
        self.click(&press.tile, button, now);
    }

    /// The pointer moved with the left button down.
    fn move_pressed(&mut self, mut press: Press, x: f64, y: f64, now: Instant) {
        let offset = x - press.start.0;
        let across = y - press.start.1;
        if !press.moved && offset.hypot(across) < DRAG_THRESHOLD {
            return;
        }
        press.moved = true;
        self.hold = Hold::Pressed(press.clone());
        let Some(index) = self.group_index(&press.tile) else {
            return;
        };
        let group = self.grouper.groups[index].clone();
        if matches!(self.drag, Drag::Idle) {
            self.begin_drag(&press.tile, now);
        }
        let item = self.metrics().item();
        let pinned = self.pinned_count();
        let count = self.grouper.groups.len();
        let destination =
            layout::drag_destination(index, offset, pinned, count, item, group.entry.is_some());
        if let Drag::Active(active) = &mut self.drag {
            active.offset = offset;
            active.drop_index = Some(destination);
            if active.preview.is_none() {
                active.preview = Some(destination);
            }
        }
        self.update_drag(x, y, now);
    }

    fn begin_drag(&mut self, id: &str, now: Instant) {
        self.drag = Drag::Active(Box::new(Active {
            id: id.to_owned(),
            offset: 0.0,
            drop_index: None,
            preview: None,
            pointer: (0.0, 0.0),
            rail: (0.0, 0.0),
            lift: Animated::at(0.0, now),
            hover: None,
            hover_ready: false,
            preview_due: None,
            drop_folder: None,
        }));
        self.effects.push(Effect::GrabPointer(true));
    }

    /// The drag's pointer moved: the lift, the app it is over, the preview slot, the folder card under it
    /// (`updateFolderDrag`).
    pub(crate) fn update_drag(&mut self, x: f64, y: f64, now: Instant) {
        let Drag::Active(active) = &self.drag else {
            return;
        };
        let id = active.id.clone();
        let pointer = self.to_output(x, y, now);
        let metrics = self.metrics();
        let Some(place) = self.tile_place_unshifted(&id, now) else {
            return;
        };
        let offset = match &self.drag {
            Drag::Active(active) => active.offset,
            _ => 0.0,
        };
        let rail = (
            place.x + metrics.item() / 2.0 + offset,
            place.y + metrics.item() / 2.0,
        );
        let lift = ((pointer.1 - rail.1).abs() - 18.0) / 34.0;
        let lift = lift.clamp(0.0, 1.0);
        let draggable = self.group(&id).is_some_and(|group| group.entry.is_some());
        let icon = self.icon;
        // The app the pointer is over: a tile's own place, not where a reorder has moved it.
        let mut candidate: Option<String> = None;
        if draggable {
            let surface = self.surface_rect(now);
            let row = self.row(now);
            let point = (x, y);
            for (index, group) in self.grouper.groups.iter().enumerate() {
                if group.id == id || group.exiting() {
                    continue;
                }
                if !group.folder && group.entry.is_none() {
                    continue;
                }
                let slot = row.slots[index];
                let centre_x =
                    metrics.item_padding() - self.scrolled(now) + slot.x + slot.width / 2.0;
                let centre_y = metrics.item_padding() + metrics.item() / 2.0;
                let _ = surface;
                if (point.0 - centre_x).abs() < icon * 0.5
                    && (point.1 - centre_y).abs() < icon * 0.65
                {
                    candidate = Some(group.id.clone());
                    break;
                }
            }
        }
        let reduced = self.reduced;
        let Drag::Active(active) = &mut self.drag else {
            return;
        };
        active.pointer = pointer;
        active.rail = rail;
        active.lift.go(
            now,
            lift,
            if reduced { 0 } else { LIFT_MS },
            Curve::OutCubic,
        );
        let current = active.hover.as_ref().map(|(id, _)| id.clone());
        if candidate != current {
            active.hover = candidate.map(|id| (id, now));
            active.hover_ready = false;
        }
        // The slot the others make room at follows the drop slot after a pause (`syncPreview`).
        if active.preview.is_none() || reduced {
            active.preview = active.drop_index;
            active.preview_due = None;
        } else if active.drop_index == active.preview || active.hover.is_some() {
            active.preview_due = None;
        } else if active.preview_due.is_none() {
            active.preview_due = Some(now + PREVIEW_DELAY);
        }
        active.drop_folder = None;
        self.update_folder_drop(pointer);
    }

    /// The tile's slot place, without what the drag moved it by.
    fn tile_place_unshifted(&self, id: &str, now: Instant) -> Option<Place> {
        let index = self.group_index(id)?;
        let row = self.row(now);
        let slot = row.slots.get(index)?;
        let metrics = self.metrics();
        let surface = self.surface_rect(now);
        Some(Place {
            x: surface.x + metrics.item_padding() - self.scrolled(now)
                + slot.x
                + (slot.width - metrics.item()) / 2.0,
            y: surface.y + metrics.item_padding(),
            width: metrics.item(),
            height: metrics.item(),
        })
    }

    /// The folder card under the drag: dropping on it adds the app where the pointer is.
    fn update_folder_drop(&mut self, pointer: (f64, f64)) {
        let Some(folder) = self.folder.open_id().map(str::to_owned) else {
            return;
        };
        let Some((card, anchor)) = self.folder.card else {
            return;
        };
        let apps = folders::find(&self.prefs.layout.folders, &folder)
            .map_or(0, |folder| folder.apps.len());
        let metrics = self.metrics();
        let inside = pointer.0 >= card.x
            && pointer.0 <= card.x + card.width
            && pointer.1 >= card.y
            && pointer.1 <= card.y + card.height;
        let bridge = (pointer.0 - anchor).abs() < self.icon * 0.8
            && pointer.1 > card.y + card.height
            && pointer.1 < card.y + card.height + metrics.item();
        if let Drag::Active(active) = &mut self.drag {
            if inside {
                active.drop_folder = Some((folder, None));
            } else if bridge {
                active.drop_folder = Some((folder, Some(apps)));
            }
        }
    }

    /// The card says where in it the pointer is, as an index into the folder's apps (`dropIndexAt`).
    pub fn set_drop_index(&mut self, index: usize) {
        if let Drag::Active(active) = &mut self.drag
            && let Some((_, at)) = &mut active.drop_folder
        {
            *at = Some(index);
        }
    }

    /// Ends the drag with the pointer released (`finishDrag`).
    pub(crate) fn finish_drag(&mut self, now: Instant) {
        let Drag::Active(active) = &self.drag else {
            return;
        };
        let active = (**active).clone();
        let id = active.id.clone();
        let folder_target = active
            .drop_folder
            .as_ref()
            .map(|(folder, _)| folder.clone())
            .or_else(|| {
                active.hover.as_ref().and_then(|(hover, _)| {
                    let is_folder = folders::find(&self.prefs.layout.folders, hover).is_some();
                    (is_folder || active.hover_ready).then(|| hover.clone())
                })
            });
        if let Some(target) = folder_target {
            if folders::find(&self.prefs.layout.folders, &target).is_some() {
                let apps = folders::find(&self.prefs.layout.folders, &target)
                    .map_or(0, |folder| folder.apps.len());
                let index = active
                    .drop_folder
                    .as_ref()
                    .and_then(|(_, index)| *index)
                    .unwrap_or(apps);
                if self.add_to_folder(&id, &target, Some(index), now) {
                    self.cancel_drag(now);
                    self.effects
                        .push(Effect::Folder(FolderCard::Page(folders::page_of(index))));
                    return;
                }
            } else if self.create_folder(&id, &target, now) {
                let created = self.folder.open_id().map(str::to_owned);
                self.cancel_drag(now);
                if let Some(created) = created {
                    self.open_folder(&created, Intent::Rename, now);
                }
                return;
            }
        }
        // An app carried up out of the dock and let go over the desktop is dropped there: the desktop plugin writes its launcher.
        let dropped = self
            .group(&id)
            .and_then(|group| group.entry.as_ref())
            .map(|entry| entry.id.clone());
        if let Some(desktop_id) = dropped
            && active.lift.value(now) >= 1.0
            && active.pointer.1 < self.surface_rect(now).y
        {
            let at = (
                self.output.x + active.pointer.0,
                self.output.y + active.pointer.1,
            );
            self.cancel_drag(now);
            self.effects.push(Effect::DropOnDesktop { desktop_id, at });
            return;
        }
        let source = self.group_index(&id);
        let Some(target) = active.drop_index else {
            self.cancel_drag(now);
            return;
        };
        let (Some(source), true) = (source, target < self.grouper.groups.len()) else {
            self.cancel_drag(now);
            return;
        };
        let item = self.metrics().item();
        let pinned = self.pinned_count();
        let count = self.grouper.groups.len();
        let drop_pinned = self.drop_pinned();
        // The preview is the slot, so the others stop moving; the tile settles into it.
        let preview_pinned = {
            let mut copy = Active {
                preview: Some(target),
                ..active
            };
            copy.preview = Some(target);
            self.drag = Drag::Active(Box::new(copy));
            self.preview_pinned_count()
        };
        let to = layout::slot_position(target, preview_pinned, count, item)
            - layout::slot_position(source, pinned, count, item);
        let from = self.drag.translate(now);
        let mut offset = Animated::at(from, now);
        offset.go(
            now,
            to,
            if self.reduced { 0 } else { SETTLE_MS },
            Curve::OutCubic,
        );
        self.drag = Drag::Settling(Box::new(Settling {
            id,
            target,
            offset,
            drop_pinned,
        }));
    }

    /// The tile has settled: the move is made and the drag state goes (`completeDrag`).
    fn complete_drag(&mut self, now: Instant) {
        let Drag::Settling(settling) = std::mem::take(&mut self.drag) else {
            return;
        };
        self.effects.push(Effect::GrabPointer(false));
        self.committing = true;
        let count = self.grouper.groups.len();
        if !settling.id.is_empty() && settling.target < count {
            self.move_group(
                &settling.id,
                settling.target,
                Some(settling.drop_pinned),
                now,
            );
        }
    }

    /// Ends the drag with nothing done (`cancelDrag`).
    pub fn cancel_drag(&mut self, _now: Instant) {
        if matches!(self.drag, Drag::Idle) {
            return;
        }
        self.drag = Drag::Idle;
        self.effects.push(Effect::GrabPointer(false));
    }

    pub(crate) fn sync_drag_motion(&mut self, _now: Instant) {}

    /// The timers of the pointer: the folder hover, the preview pause, the settle and the menu made ready.
    pub(crate) fn tick_pointer(&mut self, now: Instant) {
        match &mut self.drag {
            Drag::Active(active) => {
                if active.preview_due.is_some_and(|due| due <= now) {
                    active.preview_due = None;
                    active.preview = active.drop_index;
                }
                if let Some((hover, since)) = &active.hover
                    && !active.hover_ready
                    && now >= *since + FOLDER_HOVER
                {
                    active.hover_ready = true;
                    let hover = hover.clone();
                    // Hovering a folder long enough opens it.
                    if folders::find(&self.prefs.layout.folders, &hover).is_some() {
                        self.open_folder(&hover, Intent::Plain, now);
                        self.effects.push(Effect::Folder(FolderCard::Page(0)));
                    }
                }
            }
            Drag::Settling(settling) => {
                if !settling.offset.running(now) {
                    self.complete_drag(now);
                }
            }
            Drag::Idle => {}
        }
        if let Some((id, Some(due))) = self.menu.clone()
            && due <= now
        {
            let exiting = self.group(&id).is_none_or(|group| group.exiting());
            if exiting || self.drag.is_active() {
                self.menu = None;
            } else if let Some(tile) = self.menu_anchor(&id, now) {
                self.menu = Some((id.clone(), None));
                self.effects.push(Effect::AppMenu { group: id, tile });
            }
        }
    }

    // ---- clicks --------------------------------------------------------------------------------------------------------

    fn click(&mut self, id: &str, button: Button, now: Instant) {
        self.effects.push(Effect::Interacted);
        let Some(group) = self.group(id).cloned() else {
            return;
        };
        if group.folder {
            match button {
                Button::Right => {
                    if let Some(place) = self.tile_place(id, now) {
                        self.close_menus(now);
                        self.effects.push(Effect::FolderMenu {
                            folder: id.to_owned(),
                            at: (place.centre(), place.y),
                        });
                    }
                }
                Button::Left => {
                    if self.folder.open_id() == Some(id) {
                        self.close_folder();
                    } else {
                        self.open_folder(id, Intent::Plain, now);
                    }
                }
                Button::Middle => {}
            }
            return;
        }
        match button {
            Button::Left => self.click_app(id, now),
            Button::Middle => self.middle_click(id, now),
            Button::Right => {
                if self.menu.as_ref().is_some_and(|(open, _)| open == id) {
                    self.menu = None;
                    self.effects.push(Effect::CloseAppMenu);
                } else {
                    self.close_menus(now);
                    self.menu = Some((id.to_owned(), Some(now + MENU_PREPARE)));
                }
            }
        }
    }

    /// Opening any menu or card puts the others away and the tooltip with them (`closeMenus`).
    pub fn close_menus(&mut self, now: Instant) {
        self.dismiss_tooltip(now);
        if self.menu.take().is_some() {
            self.effects.push(Effect::CloseAppMenu);
        }
    }

    /// The app menu closed by itself: an outside click, Escape or a row.
    pub fn menu_closed(&mut self) {
        self.menu = None;
    }

    pub fn open_folder(&mut self, id: &str, intent: Intent, now: Instant) {
        if folders::find(&self.prefs.layout.folders, id).is_none() {
            return;
        }
        self.close_menus(now);
        self.folder.set_open(Some(id.to_owned()));
        self.effects.push(Effect::Folder(FolderCard::Open {
            folder: id.to_owned(),
            intent,
        }));
    }

    pub fn close_folder(&mut self) {
        if self.folder.open_id().is_some() {
            self.folder.set_open(None);
            self.effects.push(Effect::Folder(FolderCard::Close));
        }
    }

    /// The card closed by itself (an outside click or Escape).
    pub fn folder_closed(&mut self) {
        self.folder.set_open(None);
    }

    pub fn folder_dock(&mut self) -> &mut FolderDock {
        &mut self.folder
    }

    // ---- the wheel -----------------------------------------------------------------------------------------------------

    /// The wheel over the dock: it scrolls a row that overflows, else cycles the windows of the app under it
    /// (`onWheel`, throttled to one turn in 140 ms).
    pub fn wheel(&mut self, x: f64, y: f64, dx: f64, dy: f64, now: Instant) {
        let raw = if dy != 0.0 { dy } else { dx };
        if raw == 0.0 {
            return;
        }
        // Positive is the wheel turned away from the person, as the QML's `angleDelta` is; the axis is positive down.
        let delta = -DOCK_WHEEL.units_for_notches(bingux_shell_host::content::notches(raw));
        if self.scroll_row(delta, now) {
            return;
        }
        if self.prefs.scroll == crate::config::Scroll::Nothing {
            return;
        }
        let Some(tile) = self.tile_under(x, y, now) else {
            return;
        };
        if self
            .last_wheel
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_millis(140))
        {
            return;
        }
        self.last_wheel = Some(now);
        let Some(group) = self.group(&tile).cloned() else {
            return;
        };
        let signed = delta * if self.prefs.reverse { -1.0 } else { 1.0 };
        let acts = self.tracker.cycle(&group.windows, signed);
        self.act(acts);
    }

    fn scroll_row(&mut self, delta: f64, now: Instant) -> bool {
        let extent = self.scroll_extent(now);
        if delta == 0.0 || extent == 0.0 {
            return false;
        }
        self.scroll = (self.scrolled(now) - delta).clamp(0.0, extent);
        true
    }

    /// Ctrl and an arrow on a tile moves it along its section (`Keys.onLeftPressed`).
    pub fn move_tile(&mut self, id: &str, by: isize, now: Instant) {
        let Some(index) = self.group_index(id) else {
            return;
        };
        let Some(destination) = index.checked_add_signed(by) else {
            return;
        };
        self.move_group(id, destination, None, now);
    }
}
