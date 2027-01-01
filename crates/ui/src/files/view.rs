//! The file view: the list or the grid of a folder, with everything a person
//! does in it.
//!
//! [`FileView`] is what an app mounts. It shows the entries as a list with
//! columns or as a grid of tiles, and adds what both share:
//!
//! - selection with the pointer and the keyboard, a rubber band, and
//!   dragging files onto a folder;
//! - context menus on a file, on several files, on empty space and on the
//!   column headers, and the keyboard commands behind them (see
//!   `actions.rs`);
//! - inline rename, a status line, a detail card on hover;
//! - zoom, which changes the icon size and with it the view: a list at small
//!   icons, a grid at large ones (see `zoom.rs`), with Ctrl and the wheel,
//!   Ctrl and plus or minus, or a pinch;
//! - the scroll position and the selection of a folder, remembered for when
//!   the person comes back.
//!
//! Only the rows in view exist, so a folder of a hundred thousand files
//! scrolls as smoothly as one of ten. A row never holds a closure over the
//! listing: rows read the current state through [`Shared`], so a row that
//! did not change is not drawn again.
//!
//! # Keys
//!
//! These work while the list or the grid has focus. The chooser keeps
//! Ctrl+L, `/`, `~`, Alt+Up, Alt+Left, Ctrl+H and Backspace.
//!
//! | Key | Does |
//! | --- | ---- |
//! | arrows, Home, End, Page Up and Down | move the cursor; Shift extends |
//! | Enter | open the cursor row |
//! | letters | jump to the first name that starts with them (one letter again: the next name with it) |
//! | Ctrl+F | search the folder in the address bar when the owner offers a search ([`FileView::on_search`]) |
//! | Space | Quick Look: preview the selected file (see `preview.rs`) |
//! | Ctrl+A, Ctrl+Space | select all, toggle the cursor row |
//! | F2, Delete, Shift+Delete | rename, move to the Trash, delete permanently (asks first, and cannot be undone) |
//! | Ctrl+C, X, V, Z | copy, cut, paste, undo |
//! | Ctrl+Shift+N, F5 | new folder, refresh |
//! | Alt+Enter, Ctrl+I | properties |
//! | Menu, Shift+F10 | the context menu of the cursor row |
//! | Ctrl+plus, minus, 0 | one icon size up, down; back to 16 px in a list |
//! | Ctrl+1, Ctrl+2 | show a list, show a grid (the nearest icon size of each) |
//! | Ctrl+Alt+1 to 4, Ctrl+Alt+R | sort by name, size, type, date; reverse |
//! | Escape | cancel a rename, a drag or a rubber band |

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::focus::closing_scope;
use crate::prelude::tr;
use bingux_files::selection::{TypeAhead, type_ahead_target};
use bingux_files::{Entry, Listing, Selection, Sort, SortKey};
use freya::prelude::*;

use super::actions::{self, Capabilities, Command, Env, ViewControls, use_ui};
use super::columns::{ColumnHeaders, ColumnLayout, ColumnSet, plan_in, row_padding};
use super::context_menu;
use super::directory::Wants;
use super::drag::FileDrag;
use super::file_grid::GridView;
use super::file_icon::{FileIcon, file_icon_view_floating};
use super::file_list::ListView;
use super::hover_card::{Hover, HoverCard, HoverFeed, use_hover_feed};
use super::interaction::{DRAG_SLOP, Hits, Lattice, Span, reveal_offset};
use super::scroll_memory::{
    Owner, came_from, measure, measured, recall, register, remember, unregister,
};
use super::status_line::{StatusInfo, status_bar, status_line};
use super::view_state;
use super::zoom::{
    Pinch, ViewKind, Zoom, cap_for_width, default_zoom_px, kind_of, use_pinch, use_zoom, zoom_hud,
};
use crate::component::ComponentName;
use crate::controls::press::{Press, is_touch, point_of, use_press};
use crate::dnd::{
    DragAction, DragActions, DragImage, DragInfo, DragRequest, Dragger, DropTarget, Dropped,
    Format, Payload, SPRING_DELAY, use_drop_target,
};
use crate::motion::Focusable;
use crate::shell::panel::{PanelRect, PanelTrigger};
use crate::shell::use_overlays;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{BODY, Ink};

/// Two presses on one row this close together open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// A press this soon after a drag ended is the end of the drag, not a click.
const DRAG_SETTLE: Duration = Duration::from_millis(120);
/// The edge of a view where a band or drag scrolls it, as a share of one row.
const AUTOSCROLL_EDGE: f32 = 1.0;

// ---------------------------------------------------------------------------
// The rows a view shows
// ---------------------------------------------------------------------------

/// A listing and the order its entries appear in.
#[derive(Clone)]
pub(super) struct Rows {
    pub listing: Arc<Listing>,
    /// Indices into `listing.entries`, in display order.
    pub order: Arc<Vec<usize>>,
}

impl PartialEq for Rows {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.listing, &other.listing) && Arc::ptr_eq(&self.order, &other.order)
    }
}

impl Rows {
    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn entry(&self, row: usize) -> &Entry {
        &self.listing.entries[self.order[row]]
    }

    pub fn paths(&self) -> Vec<&Path> {
        (0..self.len())
            .map(|row| self.entry(row).path.as_path())
            .collect()
    }

    pub fn row_of(&self, path: &Path) -> Option<usize> {
        (0..self.len()).find(|row| self.entry(*row).path == path)
    }
}

// ---------------------------------------------------------------------------
// Gestures that outlive one event
// ---------------------------------------------------------------------------

/// A press on a row that may become a drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pending {
    pub origin: (f32, f32),
    pub row: usize,
}

/// Files being dragged.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Drag {
    pub paths: Vec<PathBuf>,
    pub label: String,
    /// The icon of the one file dragged; `None` for several.
    pub icon: Option<FileIcon>,
    /// Where the press that picked the files up was, in the window.
    pub grab: (f32, f32),
    /// The pressed row's box in the window, when the drag started: its
    /// picture follows the pointer once the drag leaves the window.
    pub area: Option<Area>,
}

/// A rubber band, in content coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Band {
    pub start: (f32, f32),
    pub current: (f32, f32),
    /// Ctrl held at the start: the band adds to the selection.
    pub additive: bool,
    pub base: Vec<PathBuf>,
    pub last: Option<Hits>,
    /// The rows an arranged view's band covered at its last move.
    pub last_rows: Option<Vec<usize>>,
    /// The pointer has left the slop circle.
    pub moved: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Gestures {
    pub pending: State<Option<Pending>>,
    pub drag: State<Option<Drag>>,
    /// The folder row a drag is over.
    pub over: State<Option<usize>>,
    /// Where the pointer is in the window, while something is dragged.
    pub pointer: State<(f32, f32)>,
    pub band: State<Option<Band>>,
    pub hover: HoverFeed,
    /// When the last drag ended.
    pub ended: State<Option<Instant>>,
    /// The window's file drag, when its host shares one with drop targets
    /// outside this view (see [`super::drag`]).
    pub session: Option<FileDrag>,
}

fn use_gestures() -> Gestures {
    Gestures {
        session: super::drag::file_drag(),
        pending: use_state(|| None),
        drag: use_state(|| None),
        over: use_state(|| None),
        pointer: use_state(|| (0.0, 0.0)),
        band: use_state(|| None),
        hover: use_hover_feed(),
        ended: use_state(|| None),
    }
}

// ---------------------------------------------------------------------------
// The context rows and tiles share
// ---------------------------------------------------------------------------

/// Everything a row, a tile and the handlers of the view need, as of the
/// latest render.
pub(super) struct Ctx {
    pub rows: Rows,
    pub env: Env,
    pub multiple: bool,
    pub folders_only: bool,
    pub on_pick: EventHandler<usize>,
    pub gestures: Gestures,
    pub press: Press,
    pub pinch: Pinch,
    pub zoom: Zoom,
    pub scroll: ScrollController,
    pub focus: AccessibilityId,
    /// The scroll viewport, in window coordinates.
    pub viewport: State<Area>,
    pub lattice: Rc<Cell<Option<Lattice>>>,
    /// The zoom factor, pitch and columns of the last frame, for anchoring.
    pub zoom_seen: Rc<Cell<Option<(f32, f32, usize)>>>,
    pub last_click: State<Option<(Instant, usize)>>,
    /// Thumbnails are allowed in this folder (not on a network mount).
    pub thumbnails: bool,
    /// The Recent place: dates read as how long ago, and a Location column.
    pub recent: bool,
    /// Ctrl+F starts a search; see [`FileView::on_search`].
    pub on_search: Option<EventHandler<String>>,
    pub home: PathBuf,
    pub wants: Wants,
    /// The docked preview pane is open.
    pub pane: State<bool>,
    /// The docked pane has the keyboard for its own keys (a click in it put it
    /// there); the list has it otherwise.
    pub pane_keys: State<bool>,
    /// The row that holds the list and the pane, in window coordinates.
    pub pane_row: State<Area>,
    /// Where the tiles of an arranged view (the desktop) sit, as of the last render.
    pub placed: Rc<RefCell<Option<super::arrange::Placed>>>,
    /// The arrangement, for a view that is one.
    pub arranged: Option<super::arrange::Arrangement>,
}

/// The latest [`Ctx`], shared by the view and its rows. Equality is identity,
/// so a row whose own data did not change is not drawn again.
#[derive(Clone)]
pub(super) struct Shared(Rc<RefCell<Rc<Ctx>>>);

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// A [`Shared`] that does not keep the view alive, for a handler the view's
/// own [`Ctx`] holds (Quick Look, opened from the menu).
pub(super) struct WeakShared(std::rc::Weak<RefCell<Rc<Ctx>>>);

impl WeakShared {
    pub fn upgrade(&self) -> Option<Shared> {
        self.0.upgrade().map(Shared)
    }
}

impl Shared {
    pub fn get(&self) -> Rc<Ctx> {
        self.0.borrow().clone()
    }

    pub fn downgrade(&self) -> WeakShared {
        WeakShared(Rc::downgrade(&self.0))
    }

    fn set(&self, ctx: Ctx) {
        *self.0.borrow_mut() = Rc::new(ctx);
    }
}

impl Ctx {
    /// Rows carry a Location column: the recent files.
    pub fn location_column(&self) -> bool {
        self.recent
    }

    /// The columns the list is drawn with: the Trash's in the Trash itself,
    /// else an ordinary folder's, with a Location column for Recent and for
    /// search results.
    pub fn column_set(&self) -> ColumnSet {
        trash_columns_or(self.location_column(), &self.env.folder)
    }

    pub fn selectable(&self, entry: &Entry) -> bool {
        !self.folders_only || entry.is_dir()
    }

    pub fn cut_dim(&self, path: &Path) -> bool {
        actions::is_cut(path)
    }

    /// Entries that are selected, in listing order of the selection.
    pub fn selected_refs(&self) -> Vec<&Entry> {
        let selection = self.env.selection.peek();
        let paths = selection.paths();
        if paths.len() <= 4 {
            return paths
                .iter()
                .filter_map(|path| {
                    self.rows
                        .listing
                        .entries
                        .iter()
                        .find(|entry| entry.path == *path)
                })
                .collect();
        }
        let by_path: HashMap<&Path, &Entry> = self
            .rows
            .listing
            .entries
            .iter()
            .map(|entry| (entry.path.as_path(), entry))
            .collect();
        paths
            .iter()
            .filter_map(|path| by_path.get(path.as_path()).copied())
            .collect()
    }

    pub fn selected_owned(&self) -> Vec<Entry> {
        self.selected_refs().into_iter().cloned().collect()
    }

    /// A row was pressed. `touch` is a finger: a tap opens a folder at once
    /// and selects (or toggles) a file.
    pub fn pressed(&self, row: usize, touch: bool) {
        if row >= self.rows.len() || self.pinch.active() {
            return;
        }
        if self
            .gestures
            .ended
            .peek()
            .is_some_and(|ended| crate::clock::elapsed(ended) < DRAG_SETTLE)
        {
            return;
        }
        let entry = self.rows.entry(row);
        if !self.selectable(entry) {
            return;
        }
        let entry_index = self.rows.order[row];
        let path = entry.path.clone();
        let mut selection = self.env.selection;
        if touch {
            if entry.is_dir() {
                selection.write().select_only(&path);
                self.env.activate.call(entry_index);
            } else if self.multiple {
                selection.write().toggle(&path);
                self.on_pick.call(entry_index);
            } else {
                selection.write().select_only(&path);
                self.on_pick.call(entry_index);
            }
            return;
        }
        let held = crate::input::held_modifiers();
        if self.multiple && held.contains(Modifiers::CONTROL) {
            selection.write().toggle(&path);
            self.on_pick.call(entry_index);
        } else if self.multiple && held.contains(Modifiers::SHIFT) {
            let paths = self.rows.paths();
            selection.write().extend_to(&path, &paths);
            self.on_pick.call(entry_index);
        } else {
            let now = crate::clock::now();
            let mut last_click = self.last_click;
            let double = last_click.peek().is_some_and(|(then, previous)| {
                previous == row && now.duration_since(then) < DOUBLE_CLICK
            });
            last_click.set(Some((now, row)));
            selection.write().select_only(&path);
            self.on_pick.call(entry_index);
            if double {
                self.env.activate.call(entry_index);
            }
        }
    }

    /// Select the row at `target` (extending with Shift when several are
    /// allowed) and report it.
    pub fn go_to(&self, target: usize, extend: bool) {
        let entry = self.rows.entry(target);
        let mut selection = self.env.selection;
        if extend && self.multiple {
            let paths = self.rows.paths();
            selection.write().extend_to(&entry.path, &paths);
        } else {
            selection.write().select_only(&entry.path);
        }
        self.on_pick.call(self.rows.order[target]);
    }

    /// The row the cursor is on.
    pub fn cursor_row(&self) -> Option<usize> {
        let selection = self.env.selection.peek();
        selection.cursor().and_then(|path| self.rows.row_of(path))
    }

    /// Where row `row`'s tile starts, in content coordinates.
    fn row_origin(&self, row: usize) -> Option<(f32, f32)> {
        if let Some(placed) = self.placed.borrow().as_ref() {
            return Some(placed.origin(row));
        }
        let lattice = self.lattice.get()?;
        let columns = lattice.columns.max(1);
        Some((
            lattice.pad_x + (row % columns) as f32 * (lattice.item_w + lattice.gap_x),
            lattice.pad_y + (row / columns) as f32 * (lattice.item_h + lattice.gap_y),
        ))
    }

    /// The launcher a file is, when the view is a desktop that shows applications by their own icon and name.
    pub fn launcher(&self, path: &Path) -> Option<&super::arrange::Launcher> {
        self.arranged.as_ref()?.launcher(path)
    }

    /// Ctrl+A.
    pub fn select_all(&self) {
        if self.multiple {
            let paths: Vec<&Path> = (0..self.rows.len())
                .filter(|row| self.selectable(self.rows.entry(*row)))
                .map(|row| self.rows.entry(row).path.as_path())
                .collect();
            let mut selection = self.env.selection;
            selection.write().select_all(&paths);
        }
    }

    /// Typing a letter: the row it jumps to.
    pub fn type_ahead(&self, typed: &str) -> Option<usize> {
        type_ahead_target(
            self.rows.len(),
            |row| self.rows.entry(row).name.as_str(),
            self.cursor_row(),
            typed,
        )
        .filter(|row| self.selectable(self.rows.entry(*row)))
    }

    /// Scrolls so `row` is fully in view.
    pub fn reveal(&self, row: usize) {
        if self.placed.borrow().is_some() {
            // A desktop does not scroll.
            return;
        }
        let Some(lattice) = self.lattice.get() else {
            return;
        };
        let columns = lattice.columns.max(1);
        let pitch = lattice.item_h + lattice.gap_y;
        let lines = self.rows.len().div_ceil(columns);
        let content = lattice.pad_y + lines as f32 * pitch;
        let mut scroll = self.scroll;
        let offset = -(<(i32, i32)>::from(scroll).1 as f32);
        // The first line has its own padding above it.
        let wanted = reveal_offset(
            row / columns,
            pitch,
            offset - lattice.pad_y,
            content,
            self.viewport.peek().height() - lattice.pad_y,
        ) + lattice.pad_y.min(0.0);
        let target = if row / columns == 0 { 0.0 } else { wanted };
        scroll.scroll_to_y(-(target.round() as i32));
    }

    // ---- menus ---------------------------------------------------------

    fn show_menu(&self, trigger: PanelTrigger, items: Vec<crate::shell::MenuItem>, keyboard: bool) {
        if items.is_empty() {
            return;
        }
        self.env
            .overlays
            .show_menu_from(Some(self.focus), trigger, items, keyboard);
    }

    /// The menu of `row`, opened at a point or from the keyboard. A row that
    /// is not selected becomes the selection first.
    pub fn row_menu(&self, row: usize, trigger: PanelTrigger, keyboard: bool) {
        if row >= self.rows.len() {
            return;
        }
        let path = self.rows.entry(row).path.clone();
        if !self.env.selection.peek().contains(&path) {
            let mut selection = self.env.selection;
            selection.write().select_only(&path);
            self.on_pick.call(self.rows.order[row]);
        }
        let selected = self.selected_owned();
        // Shift held while the menu opens adds Delete permanently to it.
        let shift = crate::input::held_modifiers().contains(Modifiers::SHIFT);
        self.show_menu(
            trigger,
            context_menu::menu_for_entries(&self.env, &selected, shift, keyboard),
            keyboard,
        );
    }

    pub fn empty_menu(&self, trigger: PanelTrigger, keyboard: bool) {
        if let Some(arranged) = &self.arranged {
            // The host owns the menu of its empty space.
            let anchor = trigger.anchor();
            let at = (anchor.x, anchor.y);
            arranged.on_background_menu.call(at);
            return;
        }
        self.show_menu(trigger, context_menu::menu_for_empty(&self.env), keyboard);
    }

    pub fn header_menu(&self, at: (f32, f32)) {
        self.show_menu(
            PanelTrigger::Pointer(at),
            context_menu::menu_for_header(&self.env),
            false,
        );
    }

    /// Menu key or Shift+F10: the menu of the cursor row, or of empty space.
    pub fn keyboard_menu(&self) {
        let area = *self.viewport.peek();
        let Some(lattice) = self.lattice.get() else {
            return;
        };
        let Some(row) = self
            .cursor_row()
            .filter(|_| !self.env.selection.peek().is_empty())
        else {
            self.empty_menu(
                PanelTrigger::Keyboard(PanelRect {
                    x: area.min_x(),
                    y: area.min_y(),
                    width: area.width(),
                    height: 0.0,
                }),
                true,
            );
            return;
        };
        let Some((origin_x, origin_y)) = self.row_origin(row) else {
            return;
        };
        let scroll = <(i32, i32)>::from(self.scroll).1 as f32;
        let x = area.min_x() + origin_x;
        let y = area.min_y() + origin_y + scroll;
        let rect = PanelRect {
            x,
            y: y.clamp(
                area.min_y(),
                area.max_y() - lattice.item_h.min(area.height()),
            ),
            width: lattice.item_w.min(area.width()),
            height: lattice.item_h,
        };
        self.row_menu(row, PanelTrigger::Keyboard(rect), true);
    }

    // ---- the keyboard --------------------------------------------------

    /// The keys both views share. Returns true when the key was used.
    pub fn common_key(&self, event: &Event<KeyboardEventData>, typed: &RefCell<TypeAhead>) -> bool {
        let ctrl = event.modifiers.contains(Modifiers::CONTROL);
        let alt = event.modifiers.contains(Modifiers::ALT);
        let shift = event.modifiers.contains(Modifiers::SHIFT);
        if self.env.ui.rename.peek().is_some() {
            return false;
        }
        // A desktop has one size of icon and no list to switch to.
        if self.arranged.is_none() && self.zoom.key(event) {
            return true;
        }
        match &event.key {
            Key::Named(NamedKey::Escape) => {
                let mut gestures = self.gestures;
                let busy = gestures.drag.peek().is_some() || gestures.band.peek().is_some();
                gestures.drag.set_if_modified(None);
                gestures.band.set_if_modified(None);
                gestures.pending.set_if_modified(None);
                gestures.over.set_if_modified(None);
                if let Some(session) = gestures.session {
                    session.end();
                }
                return busy;
            }
            Key::Named(NamedKey::ContextMenu) => {
                self.keyboard_menu();
                return true;
            }
            Key::Named(NamedKey::F10) if shift && !ctrl && !alt => {
                self.keyboard_menu();
                return true;
            }
            Key::Named(NamedKey::Enter) if !alt && !ctrl => {
                if let Some(row) = self.cursor_row() {
                    self.env.activate.call(self.rows.order[row]);
                    return true;
                }
                return false;
            }
            Key::Character(text) if ctrl && !alt && !shift => {
                let view = &self.env.view;
                match text.to_ascii_lowercase().as_str() {
                    "f" if self.on_search.is_some() => {
                        if let Some(start) = &self.on_search {
                            start.call(String::new());
                        }
                        return true;
                    }
                    "a" => {
                        self.select_all();
                        return true;
                    }
                    " " => {
                        if let Some(row) = self.cursor_row() {
                            let path = self.rows.entry(row).path.clone();
                            let mut selection = self.env.selection;
                            selection.write().toggle(&path);
                        }
                        return true;
                    }
                    "1" if self.arranged.is_none() => {
                        view.zoom.show(ViewKind::List);
                        return true;
                    }
                    "2" if self.arranged.is_none() => {
                        view.zoom.show(ViewKind::Grid);
                        return true;
                    }
                    _ => {}
                }
            }
            Key::Character(text) if ctrl && alt && !shift => {
                let view = &self.env.view;
                let by = |key: SortKey| {
                    view.set_sort.call(Sort {
                        key,
                        descending: false,
                        ..view.sort
                    });
                };
                match text.to_ascii_lowercase().as_str() {
                    "1" => by(SortKey::Name),
                    "2" => by(SortKey::Size),
                    "3" => by(SortKey::Kind),
                    "4" => by(SortKey::Modified),
                    "r" => view.set_sort.call(Sort {
                        descending: !view.sort.descending,
                        ..view.sort
                    }),
                    _ => return false,
                }
                return true;
            }
            _ => {}
        }
        let selected = self.selected_owned();
        if actions::handle_key(&self.env, &selected, event) {
            return true;
        }
        if let Key::Character(text) = &event.key
            && !ctrl
            && !alt
            && text.chars().count() == 1
            && text != " "
            && text != "/"
            && text != "~"
        {
            // Typing a name jumps to the first one that starts with it, as
            // in Finder and Nautilus: one letter again moves on to the next
            // name with it. Ctrl+F is the search.
            let prefix = typed
                .borrow_mut()
                .push(text.chars().next().unwrap_or(' '), crate::clock::now())
                .to_string();
            if let Some(target) = self.type_ahead(&prefix) {
                self.go_to(target, false);
                self.reveal(target);
            }
            return true;
        }
        false
    }

    // ---- pointer gestures ---------------------------------------------

    /// The pointer went down on a row with the mouse.
    pub fn row_pointer_down(&self, row: usize, event: &Event<PointerEventData>) {
        let PointerEventData::Mouse(mouse) = event.data() else {
            return;
        };
        // The blank part of a row belongs to the rubber band behind it.
        if mouse.button == Some(MouseButton::Left) && !self.over_name(row, point_of(event).0) {
            return;
        }
        event.stop_propagation();
        self.focus.request_focus();
        match mouse.button {
            Some(MouseButton::Right) => {
                let at = point_of(event);
                self.row_menu(row, PanelTrigger::Pointer(at), false);
            }
            Some(MouseButton::Left) => {
                let mut pending = self.gestures.pending;
                pending.set(Some(Pending {
                    origin: point_of(event),
                    row,
                }));
            }
            // A middle click opens a folder in a tab of its own, as in a
            // browser, where the host has tabs.
            Some(MouseButton::Middle) if self.env.caps.new_tab && row < self.rows.len() => {
                let entry = self.rows.entry(row);
                if entry.is_dir() {
                    self.env.open_new_tab.call(entry.path.clone());
                }
            }
            _ => {}
        }
    }

    /// Whether a press at window x `x` on a list row is on its icon or name,
    /// where it takes the file, and not on the blank part of the row, where
    /// it starts a rubber band.
    pub fn over_name(&self, row: usize, x: f32) -> bool {
        if self.zoom.kind() == ViewKind::Grid || row >= self.rows.len() {
            return true;
        }
        let left = self.viewport.peek().min_x() + row_padding();
        let text_start = left
            + super::columns::gutter(f32::from(self.zoom.px_now()))
            + super::columns::CELL_PADDING.px();
        let text = crate::controls::path_label::measure_text(&self.rows.entry(row).name, BODY);
        x >= left && x <= text_start + text + S2.px()
    }

    /// The pointer went down on empty space.
    pub fn background_pointer_down(&self, event: &Event<PointerEventData>) {
        let PointerEventData::Mouse(mouse) = event.data() else {
            return;
        };
        let at = point_of(event);
        let area = *self.viewport.peek();
        // The scrollbar belongs to the scroll view; a desktop has none.
        if self.arranged.is_none() && at.0 > area.max_x() - S4.px() {
            return;
        }
        let held = crate::input::held_modifiers();
        let additive = held.contains(Modifiers::CONTROL) || held.contains(Modifiers::SHIFT);
        match mouse.button {
            Some(MouseButton::Right) => {
                if !additive {
                    let mut selection = self.env.selection;
                    selection.write().clear();
                }
                self.empty_menu(PanelTrigger::Pointer(at), false);
            }
            Some(MouseButton::Left) => {
                self.focus.request_focus();
                let base = if additive {
                    self.env.selection.peek().paths().to_vec()
                } else {
                    let mut selection = self.env.selection;
                    selection.write().clear();
                    Vec::new()
                };
                let start = self.to_content(at);
                let mut band = self.gestures.band;
                band.set(Some(Band {
                    start,
                    current: start,
                    additive,
                    base,
                    last: None,
                    last_rows: None,
                    moved: false,
                }));
            }
            _ => {}
        }
    }

    /// A window point in content coordinates.
    fn to_content(&self, at: (f32, f32)) -> (f32, f32) {
        let area = *self.viewport.peek();
        let scroll = <(i32, i32)>::from(self.scroll).1 as f32;
        (at.0 - area.min_x(), at.1 - area.min_y() - scroll)
    }

    /// The row at a window point, worked out from where the content is
    /// scrolled to and not from the pointer events, which a glide does not
    /// send. `None` outside the viewport and between items.
    pub fn row_at(&self, at: (f32, f32)) -> Option<usize> {
        let area = *self.viewport.peek();
        if at.0 < area.min_x()
            || at.0 >= area.max_x()
            || at.1 < area.min_y()
            || at.1 >= area.max_y()
        {
            return None;
        }
        let point = self.to_content(at);
        if let Some(placed) = self.placed.borrow().as_ref() {
            return placed.row_at(point).filter(|row| *row < self.rows.len());
        }
        self.lattice
            .get()?
            .hits(Span::between(point, point))?
            .indices()
            .next()
            .filter(|row| *row < self.rows.len())
    }

    /// The pointer moved anywhere in the window.
    pub fn pointer_moved(&self, event: &Event<PointerEventData>) {
        self.press.moved(event);
        if is_touch(event) {
            return;
        }
        let at = point_of(event);
        let mut gestures = self.gestures;
        gestures.hover.pointer(at);
        let pending = *gestures.pending.peek();
        if let Some(pending) = pending {
            let moved = (at.0 - pending.origin.0).hypot(at.1 - pending.origin.1);
            if moved > DRAG_SLOP && pending.row < self.rows.len() {
                self.start_drag(pending.row, pending.origin);
                gestures.pending.set(None);
            }
        }
        if gestures.drag.peek().is_some() {
            gestures.pointer.set(at);
            if self.hand_off(at) {
                return;
            }
            self.autoscroll(at.1);
        }
        let band = gestures.band.peek().clone();
        if let Some(mut band) = band {
            let current = self.to_content(at);
            let far = (current.0 - band.start.0).hypot(current.1 - band.start.1);
            if !band.moved && far < DRAG_SLOP {
                return;
            }
            band.moved = true;
            band.current = current;
            self.autoscroll(at.1);
            self.apply_band(&mut band);
            gestures.band.set(Some(band));
        }
    }

    fn start_drag(&self, row: usize, grab: (f32, f32)) {
        let entry = self.rows.entry(row);
        let path = entry.path.clone();
        let mut selection = self.env.selection;
        if !selection.peek().contains(&path) {
            selection.write().select_only(&path);
        }
        let paths: Vec<PathBuf> = selection.peek().paths().to_vec();
        let (label, icon) = match paths.as_slice() {
            [_] => (entry.name.clone(), Some(FileIcon::for_entry(entry))),
            many => (crate::tr!("ui-run-whole-items", count = many.len()), None),
        };
        let area = self.row_area(row);
        let mut gestures = self.gestures;
        gestures.drag.set(Some(Drag {
            paths,
            label,
            icon,
            grab,
            area,
        }));
        if let Some(session) = gestures.session {
            session.begin();
        }
    }

    /// Row `row`'s box in the window, as it is drawn now; `None` when it is
    /// not wholly in view.
    fn row_area(&self, row: usize) -> Option<Area> {
        let lattice = self.lattice.get()?;
        let viewport = *self.viewport.peek();
        let scroll = <(i32, i32)>::from(self.scroll).1 as f32;
        let (origin_x, origin_y) = self.row_origin(row)?;
        let x = viewport.min_x() + origin_x;
        let y = viewport.min_y() + scroll + origin_y;
        let area = Area::new((x, y).into(), (lattice.item_w, lattice.item_h).into());
        (area.min_y() >= viewport.min_y() && area.max_y() <= viewport.max_y()).then_some(area)
    }

    /// The pointer left the window with files in hand: give the drag to the
    /// system, so the files can land in another window or program. Returns
    /// whether it did; the view's own drag is then over, as if cancelled.
    fn hand_off(&self, at: (f32, f32)) -> bool {
        let window = crate::surface::window_size_peek();
        let outside = at.0 < 0.0 || at.1 < 0.0 || at.0 >= window.width || at.1 >= window.height;
        if !outside {
            return false;
        }
        let dragger = Dragger::here();
        if !dragger.reaches_other_programs() {
            return false;
        }
        let Some(drag) = self.gestures.drag.peek().clone() else {
            return false;
        };
        let request = DragRequest::new(Payload::files(&drag.paths), drag.grab)
            .actions(DragActions::COPY_MOVE);
        let request = match drag.area {
            Some(area) => request.area(area),
            None => request.image(DragImage::None),
        };
        if !dragger.start(request) {
            return false;
        }
        // No pointer release comes back to this window: end the view's part
        // here.
        self.press.release();
        let mut gestures = self.gestures;
        gestures.drag.set(None);
        gestures.over.set_if_modified(None);
        gestures.ended.set(Some(crate::clock::now()));
        if let Some(session) = gestures.session {
            session.end();
        }
        true
    }

    /// Where files dropped at `at` (from the view's top-left) go: the folder
    /// row under it, or the folder shown. Marks the row. `None` where a drop
    /// cannot go (the Recent place, a row that is not a folder in a list of
    /// recent files).
    fn drop_folder(&self, at: (f32, f32)) -> Option<PathBuf> {
        let viewport = *self.viewport.peek();
        let point = (viewport.min_x() + at.0, viewport.min_y() + at.1);
        let row = self
            .row_at(point)
            .filter(|row| self.rows.entry(*row).is_dir());
        let mut over = self.gestures.over;
        over.set_if_modified(row);
        match row {
            Some(row) => Some(self.rows.entry(row).path.clone()),
            None if self.recent => None,
            None => Some(self.rows.listing.path.clone()),
        }
    }

    /// Files dropped from another window or program.
    fn drop_files(&self, dropped: &Dropped) {
        let paths = dropped.data.files();
        let Some(dest) = self.drop_folder(dropped.position) else {
            return;
        };
        let mut over = self.gestures.over;
        over.set_if_modified(None);
        if paths.is_empty() {
            return;
        }
        let selected = self.selected_owned();
        actions::run(
            &self.env,
            &selected,
            Command::MoveInto {
                paths,
                dest,
                copy: dropped.action == DragAction::Copy,
            },
        );
    }

    /// A drag rested on a folder row: open the folder, so the files can be
    /// dropped further in.
    fn spring_open(&self, at: (f32, f32)) {
        let viewport = *self.viewport.peek();
        let point = (viewport.min_x() + at.0, viewport.min_y() + at.1);
        if let Some(row) = self
            .row_at(point)
            .filter(|row| self.rows.entry(*row).is_dir())
        {
            self.env.activate.call(self.rows.order[row]);
        }
    }

    /// Scroll while a band or a drag is held past the top or bottom edge.
    fn autoscroll(&self, pointer_y: f32) {
        let area = *self.viewport.peek();
        if self.placed.borrow().is_some() {
            return;
        }
        let Some(lattice) = self.lattice.get() else {
            return;
        };
        let edge = lattice.item_h * AUTOSCROLL_EDGE;
        let over = if pointer_y < area.min_y() + edge {
            pointer_y - (area.min_y() + edge)
        } else if pointer_y > area.max_y() - edge {
            pointer_y - (area.max_y() - edge)
        } else {
            return;
        };
        let mut scroll = self.scroll;
        let now = <(i32, i32)>::from(scroll).1;
        scroll.scroll_to_y(now - (over * 0.5) as i32);
    }

    fn apply_band(&self, band: &mut Band) {
        let span = Span::between(band.start, band.current);
        let hit_rows: Vec<usize> = if let Some(placed) = self.placed.borrow().as_ref() {
            let rows = placed.rows_in(span);
            if band.last_rows.as_ref() == Some(&rows) {
                return;
            }
            band.last_rows = Some(rows.clone());
            rows
        } else {
            let Some(lattice) = self.lattice.get() else {
                return;
            };
            let hits = lattice.hits(span);
            if hits == band.last {
                return;
            }
            band.last = hits;
            hits.into_iter().flat_map(Hits::indices).collect()
        };
        let mut selection = self.env.selection;
        let picked: Vec<&Path> = hit_rows
            .into_iter()
            .filter(|row| *row < self.rows.len() && self.selectable(self.rows.entry(*row)))
            .map(|row| self.rows.entry(row).path.as_path())
            .collect();
        let mut next = Selection::new();
        if band.additive {
            let have: HashSet<&Path> = band.base.iter().map(PathBuf::as_path).collect();
            let mut all: Vec<&Path> = band.base.iter().map(PathBuf::as_path).collect();
            all.extend(picked.iter().copied().filter(|path| !have.contains(path)));
            next.select_all(&all);
        } else {
            next.select_all(&picked);
        }
        if let Some(last) = picked.last() {
            next.set_cursor(last);
        }
        selection.set(next);
    }

    /// The pointer went up anywhere.
    pub fn pointer_up(&self) {
        self.press.release();
        let mut gestures = self.gestures;
        gestures.pending.set_if_modified(None);
        if gestures.band.peek().as_ref().is_some_and(|band| band.moved) {
            gestures.ended.set(Some(crate::clock::now()));
        }
        gestures.band.set_if_modified(None);
        let drag = gestures.drag.peek().clone();
        let over = *gestures.over.peek();
        // A folder outside the list that the pointer was released over: a
        // place of the sidebar, a tab.
        let outside = gestures.session.and_then(|session| session.end());
        if let Some(drag) = drag {
            gestures.drag.set(None);
            gestures.over.set_if_modified(None);
            gestures.ended.set(Some(crate::clock::now()));
            let dest = match over.filter(|row| *row < self.rows.len()) {
                Some(row) if self.rows.entry(row).is_dir() => {
                    Some(self.rows.entry(row).path.clone())
                }
                Some(_) => None,
                None => outside,
            };
            if dest.is_none()
                && let Some(arranged) = &self.arranged
                && let Some(placed) = self.placed.borrow().as_ref()
            {
                // Dropped on the empty desktop: the files take the cells under them.
                let now = *gestures.pointer.peek();
                let delta = placed.cells_for((now.0 - drag.grab.0, now.1 - drag.grab.1));
                let moving: Vec<usize> = drag
                    .paths
                    .iter()
                    .filter_map(|path| self.rows.row_of(path))
                    .collect();
                let moved = placed.moved(&moving, delta);
                let changed: Vec<(String, super::arrange::Cell)> = moved
                    .into_iter()
                    .filter(|(row, cell)| placed.cells.get(*row) != Some(cell))
                    .map(|(row, (column, line))| {
                        (
                            self.rows.entry(row).name.clone(),
                            (column as u32, line as u32),
                        )
                    })
                    .collect();
                if !changed.is_empty() {
                    arranged.on_place.call(changed);
                }
            }
            if let Some(dest) = dest {
                let copy = crate::input::held_modifiers().contains(Modifiers::CONTROL);
                let selected = self.selected_owned();
                actions::run(
                    &self.env,
                    &selected,
                    Command::MoveInto {
                        paths: drag.paths,
                        dest,
                        copy,
                    },
                );
            }
        }
    }

    /// The pointer entered a row. A drag over a folder makes it the drop
    /// target; otherwise the detail card is armed.
    pub fn row_enter(&self, row: usize, event: &Event<PointerEventData>) {
        if is_touch(event) || row >= self.rows.len() {
            return;
        }
        let mut gestures = self.gestures;
        if let Some(drag) = gestures.drag.peek().as_ref() {
            let entry = self.rows.entry(row);
            if entry.is_dir() && !drag.paths.contains(&entry.path) {
                gestures.over.set_if_modified(Some(row));
            }
            return;
        }
        if gestures.band.peek().is_some() {
            return;
        }
        gestures.hover.enter(Hover {
            row,
            at: point_of(event),
        });
    }

    pub fn row_leave(&self, row: usize) {
        let mut gestures = self.gestures;
        if *gestures.over.peek() == Some(row) {
            gestures.over.set(None);
        }
        gestures.hover.leave(row);
    }
}

// ---------------------------------------------------------------------------
// The public component
// ---------------------------------------------------------------------------

/// The list or the grid of a folder, with its menus, status line and zoom;
/// see the module documentation.
///
/// The caller owns the [`Selection`] and the order: [`Listing::select`] makes
/// the order, [`Sort`] and the show-hidden switch are the caller's.
#[derive(PartialEq)]
pub struct FileView {
    listing: Arc<Listing>,
    order: Arc<Vec<usize>>,
    selection: State<Selection>,
    icon_px: Option<State<u16>>,
    sort: Sort,
    multiple: bool,
    folders_only: bool,
    autofocus: bool,
    /// The corners of the view that sit in the window's rounded corners; the
    /// view paints the window's radius there and is square elsewhere.
    corners: Corners,
    /// Set for a desktop: see [`FileView::arranged`].
    arranged: Option<super::arrange::Arrangement>,
    show_hidden: bool,
    on_search: Option<EventHandler<String>>,
    caps: Capabilities,
    new_folder: Option<State<u32>>,
    focus: Option<State<u32>>,
    pane: Option<State<bool>>,
    bookmarks: Arc<Vec<PathBuf>>,
    thumbnails: bool,
    status_bar: bool,
    owner: Owner,
    placeholder: Option<Element>,
    on_sort: EventHandler<SortKey>,
    on_sort_set: EventHandler<Sort>,
    on_pick: EventHandler<usize>,
    on_activate: EventHandler<usize>,
    on_show_hidden: EventHandler<bool>,
    on_refresh: EventHandler<()>,
    on_open_folder: EventHandler<PathBuf>,
    on_open_new_tab: EventHandler<PathBuf>,
    on_bookmarks_changed: EventHandler<()>,
    on_problem: EventHandler<String>,
}

impl FileView {
    /// A view of `order` (indices into `listing.entries`).
    pub fn new(listing: Arc<Listing>, order: Arc<Vec<usize>>, selection: State<Selection>) -> Self {
        FileView {
            listing,
            order,
            selection,
            icon_px: None,
            sort: Sort::default(),
            multiple: false,
            folders_only: false,
            autofocus: false,
            corners: Corners::None,
            arranged: None,
            show_hidden: false,
            on_search: None,
            caps: Capabilities::CHOOSER,
            new_folder: None,
            focus: None,
            pane: None,
            bookmarks: Arc::new(Vec::new()),
            thumbnails: true,
            status_bar: false,
            owner: 0,
            placeholder: None,
            on_sort: EventHandler::new(|_: SortKey| {}),
            on_sort_set: EventHandler::new(|_: Sort| {}),
            on_pick: EventHandler::new(|_: usize| {}),
            on_activate: EventHandler::new(|_: usize| {}),
            on_show_hidden: EventHandler::new(|_: bool| {}),
            on_refresh: EventHandler::new(|_: ()| {}),
            on_open_folder: EventHandler::new(|_: PathBuf| {}),
            on_open_new_tab: EventHandler::new(|_: PathBuf| {}),
            on_bookmarks_changed: EventHandler::new(|_: ()| {}),
            on_problem: EventHandler::new(|_: String| {}),
        }
    }

    /// Where the icon size (the zoom level, one of `zoom::LADDER`) lives.
    /// The view reads it, changes it when the person zooms or picks a list or
    /// a grid, and remembers it for the folder. The owner sets it to the
    /// folder's remembered level, or 16 px, when it opens a folder. Without
    /// one the view keeps its own, at 16 px.
    pub fn icon_px(mut self, level: State<u16>) -> Self {
        self.icon_px = Some(level);
        self
    }

    /// The order the column headers show as sorted.
    pub fn sort(mut self, sort: Sort) -> Self {
        self.sort = sort;
        self
    }

    /// Allow several rows to be selected.
    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }

    /// Dim the files and make only folders selectable.
    pub fn folders_only(mut self, folders_only: bool) -> Self {
        self.folders_only = folders_only;
        self
    }

    /// Take keyboard focus when the view appears, so arrows, letters and
    /// shortcuts work at once; a chooser that opens on a name field leaves it
    /// off.
    pub fn autofocus(mut self, autofocus: bool) -> Self {
        self.autofocus = autofocus;
        self
    }

    /// The corners of the view that sit in the window's own rounded corners,
    /// at [`Radius::Window`]. The view's painted corners are what its focus
    /// ring follows; the default is square.
    pub fn corners(mut self, corners: Corners) -> Self {
        self.corners = corners;
        self
    }

    /// Show the files on a free grid, each at its own cell, as a desktop does: no list, no zoom, no scrolling, and no menu for the
    /// empty space (the host's, through [`Arrangement::on_background_menu`](super::Arrangement::on_background_menu)). The tiles, the
    /// selection, the rubber band, the keys, rename, the Trash and the menu of a file are the grid's own, at the icon size given by
    /// [`FileView::icon_px`] (a grid level).
    pub fn arranged(mut self, arrangement: super::arrange::Arrangement) -> Self {
        self.arranged = Some(arrangement);
        self
    }

    /// Hidden files are shown. Only the menu's check mark reads this.
    pub fn show_hidden(mut self, show_hidden: bool) -> Self {
        self.show_hidden = show_hidden;
        self
    }

    /// Ctrl+F calls this (with an empty text) so the owner can start a
    /// search in its address bar. Letters typed on the list jump to a name.
    pub fn on_search(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_search = Some(handler.into());
        self
    }

    /// What this kind of window may do to files. A chooser changes files and
    /// opens nothing elsewhere; see [`Capabilities`].
    pub fn caps(mut self, caps: Capabilities) -> Self {
        self.caps = caps;
        self
    }

    /// Say how many items there are, what is selected and how much room the
    /// drive has in a bar along the bottom of the view, as Finder's status
    /// bar does, instead of the pill that floats over the list's corner. A
    /// window that browses files wants the bar; a file chooser keeps the
    /// pill, as it has a footer of its own.
    pub fn status_bar(mut self, docked: bool) -> Self {
        self.status_bar = docked;
        self
    }

    /// Creates a folder and starts naming it each time the number goes up,
    /// as a toolbar's New folder button does.
    /// Whether the docked preview pane is open. The owner passes it when it
    /// has a toolbar button that shows and hides the pane; without it the view
    /// keeps the state itself (Space, Alt+P and F3 still work).
    pub fn preview_pane(mut self, open: State<bool>) -> Self {
        self.pane = Some(open);
        self
    }

    pub fn new_folder(mut self, trigger: State<u32>) -> Self {
        self.new_folder = Some(trigger);
        self
    }

    /// Takes keyboard focus each time the number goes up, as when an address
    /// bar closes and the keys should reach the list again.
    pub fn focus(mut self, trigger: State<u32>) -> Self {
        self.focus = Some(trigger);
        self
    }

    /// The folders that are bookmarks, so a menu offers Add or Remove.
    pub fn bookmarks(mut self, bookmarks: Arc<Vec<PathBuf>>) -> Self {
        self.bookmarks = bookmarks;
        self
    }

    /// Pictures may be drawn as thumbnails. Off for a network folder, where
    /// reading every picture would be slow.
    pub fn thumbnails(mut self, thumbnails: bool) -> Self {
        self.thumbnails = thumbnails;
        self
    }

    /// Whose remembered scroll position and selection this view keeps. A
    /// host with several views of one folder, like the tabs of the Files app,
    /// gives each its own number, so each comes back to its own place.
    /// Without one the view is owner 0.
    pub(super) fn remember_for(mut self, owner: Owner) -> Self {
        self.owner = owner;
        self
    }

    /// What to draw, centred, when there is nothing to list, such as an
    /// empty-folder message. The menu of empty space, drops and the rubber
    /// band still work, so a person can make the first folder.
    pub fn placeholder(mut self, placeholder: impl Into<Element>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// A column header was pressed.
    pub fn on_sort(mut self, handler: impl Into<EventHandler<SortKey>>) -> Self {
        self.on_sort = handler.into();
        self
    }

    /// A menu or a key chose a whole new order.
    pub fn on_sort_set(mut self, handler: impl Into<EventHandler<Sort>>) -> Self {
        self.on_sort_set = handler.into();
        self
    }

    /// A row was picked by the pointer or the keyboard. Gets the entry's index
    /// in the listing.
    pub fn on_pick(mut self, handler: impl Into<EventHandler<usize>>) -> Self {
        self.on_pick = handler.into();
        self
    }

    /// A row was opened: double-clicked, tapped (a folder), or Enter on the
    /// cursor row. Gets the entry's index in the listing.
    pub fn on_activate(mut self, handler: impl Into<EventHandler<usize>>) -> Self {
        self.on_activate = handler.into();
        self
    }

    /// The menu or Ctrl+H changed whether hidden files show.
    pub fn on_show_hidden(mut self, handler: impl Into<EventHandler<bool>>) -> Self {
        self.on_show_hidden = handler.into();
        self
    }

    /// F5 or the menu asked to read the folder again.
    pub fn on_refresh(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.on_refresh = handler.into();
        self
    }

    /// A menu asked to go into a folder.
    pub fn on_open_folder(mut self, handler: impl Into<EventHandler<PathBuf>>) -> Self {
        self.on_open_folder = handler.into();
        self
    }

    /// A menu asked to open a folder in a new tab.
    pub fn on_open_new_tab(mut self, handler: impl Into<EventHandler<PathBuf>>) -> Self {
        self.on_open_new_tab = handler.into();
        self
    }

    /// A bookmark was added or removed.
    pub fn on_bookmarks_changed(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.on_bookmarks_changed = handler.into();
        self
    }

    /// Something went wrong that the status line cannot say well; for a
    /// footer that shows problems.
    pub fn on_problem(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_problem = handler.into();
        self
    }
}

impl Component for FileView {
    fn render_key(&self) -> DiffKey {
        // A view belongs to one tab and one folder: another tab, or another
        // folder, is a new view, scrolled to where that tab left it. The
        // listing of the same folder arriving, growing or changing is not.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&self.owner, &mut hasher);
        std::hash::Hash::hash(&self.listing.path, &mut hasher);
        std::hash::Hash::hash(&self.listing.recent, &mut hasher);
        DiffKey::U64(std::hash::Hasher::finish(&hasher))
    }

    fn render(&self) -> impl IntoElement {
        let direction = crate::controls::direction::use_direction();
        #[cfg(test)]
        super::hover_card::renders::view();
        let tokens = use_tokens();
        let compact = is_compact();
        let overlays = use_overlays();
        let ui = use_ui();
        let own_level = use_state(default_zoom_px);
        let level = self.icon_px.unwrap_or(own_level);
        // The size the last view of this tab had: the first frame is laid
        // out in it, not in nothing (see `scroll_memory::Measured`).
        let mounted = measured(self.owner);
        let viewport = use_state(move || mounted.viewport);
        let zoom = use_zoom(level, cap_for_width(viewport.read().width()));
        let pinch = use_pinch(zoom);
        // A level the person chooses is remembered for the folder. The one the
        // owner opens it with is not a choice, so it is not written back.
        {
            let folder = (!self.listing.recent).then(|| self.listing.path.clone());
            let sort = self.sort;
            use_side_effect_with_deps(&zoom.chosen(), move |chosen: &Option<u16>| {
                if let (Some(px), Some(folder)) = (*chosen, &folder) {
                    view_state::remember_folder(
                        folder,
                        view_state::FolderView {
                            icon_px: px,
                            sort: sort.into(),
                        },
                    );
                }
            });
        }
        let layout = use_state(ColumnLayout::load);
        let gestures = use_gestures();
        let press = use_press();
        let last_click = use_state(|| None::<(Instant, usize)>);
        let origin = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let typed = use_hook(|| Rc::new(RefCell::new(TypeAhead::new())));
        let lattice = use_hook(|| Rc::new(Cell::new(None::<Lattice>)));
        let zoom_seen = use_hook(|| Rc::new(Cell::new(None::<(f32, f32, usize)>)));
        let home = use_hook(super::directory::home_folder);
        let wants = try_consume_context::<Wants>().unwrap_or_default();
        let recent = self.listing.recent;
        let folder = (!recent).then(|| self.listing.path.clone());
        let column_set = trash_columns_or(recent, &folder);

        // Where this folder left off, when the person was here before.
        let key = self.listing.path.clone();
        let owner = self.owner;
        let restored = use_hook({
            let key = key.clone();
            move || recall(owner, &key)
        });
        let scroll = use_hook({
            let saved = restored.as_ref().map_or(0, |remembered| remembered.scroll);
            move || ScrollController::new(0, saved)
        });
        let selection = self.selection;
        // What was selected here before comes back once the rows are in: at
        // once for a listing that is whole, when the folder has been read for
        // one that is not.
        let selection_restored = use_hook(|| Rc::new(Cell::new(false)));
        if !selection_restored.get() {
            let mut selection = selection;
            let listing = &self.listing;
            let has = |path: &Path| listing.entries.iter().any(|entry| entry.path == *path);
            let wanted: &[PathBuf] = restored
                .as_ref()
                .map_or(&[], |remembered| &remembered.selection);
            let from = came_from(owner, &key);
            if !selection.peek().is_empty() || (wanted.is_empty() && from.is_none()) {
                selection_restored.set(true);
            } else {
                let present: Vec<&Path> = wanted
                    .iter()
                    .map(PathBuf::as_path)
                    .filter(|path| has(path))
                    .collect();
                let child = from.filter(|child| has(child));
                if !present.is_empty() {
                    // Rows that are still coming may hold more of it.
                    if present.len() == wanted.len() || listing.complete {
                        selection.write().select_all(&present);
                        selection_restored.set(true);
                    }
                } else if let Some(child) = child {
                    selection.write().select_only(&child);
                    selection_restored.set(true);
                } else if listing.complete {
                    selection_restored.set(true);
                }
            }
        }
        // Recording the folder is what the drop does, and what a move of the
        // tab to another window asks for while this view is still on show.
        let record: Rc<dyn Fn()> = Rc::new({
            let path = key.clone();
            move || {
                let paths = selection.peek().paths().to_vec();
                remember(owner, &path, <(i32, i32)>::from(scroll).1, paths);
            }
        });
        let flush_token = use_hook({
            let record = record.clone();
            move || (owner != 0).then(|| register(owner, move || record()))
        });
        use_drop(move || {
            if let Some(token) = flush_token {
                unregister(token);
            }
            record();
        });
        // Rows that come and go under a resting pointer leave no hover to
        // end: forget it, so the detail card of a row that is gone hides. A
        // zoom or a resize lays the rows out again with no pointer event, so
        // the row the card was for is somewhere else: it goes too.
        use_side_effect_with_deps(
            &(self.order.len(), zoom.px(), viewport.read().width() as i32),
            move |_| gestures.hover.clear(),
        );

        let rows = Rows {
            listing: self.listing.clone(),
            order: self.order.clone(),
        };
        let on_activate = self.on_activate.clone();
        // Quick Look is opened through the environment, from a menu as well
        // as from the keyboard; the handler reaches the view's context
        // without keeping it alive.
        let preview_target = use_hook(|| Rc::new(RefCell::new(None::<WeakShared>)));
        // Whether the docked preview pane is open: the owner's, when it has a
        // toolbar button for it, else the view's own.
        let own_pane = use_state(|| false);
        let pane = self.pane.unwrap_or(own_pane);
        let pane_row = use_state(move || mounted.pane_row);
        let pane_keys = use_state(|| false);
        // What this view measured is what the next one of the tab starts from.
        use_side_effect_with_deps(
            &(*viewport.read(), *pane_row.read()),
            move |&(viewport, pane_row)| {
                measure(owner, |measured| {
                    measured.viewport = viewport;
                    measured.pane_row = pane_row;
                });
            },
        );
        let env = Env {
            folder,
            home: home.clone(),
            caps: self.caps,
            overlays,
            ui,
            selection,
            listing: self.listing.clone(),
            order: self.order.clone(),
            reload: {
                let on_refresh = self.on_refresh.clone();
                let wants = wants.clone();
                EventHandler::new(move |()| {
                    wants.refresh();
                    on_refresh.call(());
                })
            },
            open_folder: self.on_open_folder.clone(),
            activate: EventHandler::new(move |index: usize| on_activate.call(index)),
            open_new_tab: self.on_open_new_tab.clone(),
            bookmarks: self.bookmarks.clone(),
            bookmarks_changed: self.on_bookmarks_changed.clone(),
            view: ViewControls {
                show_hidden: self.show_hidden,
                set_show_hidden: self.on_show_hidden.clone(),
                sort: self.sort,
                set_sort: self.on_sort_set.clone(),
                zoom,
                layout,
            },
            focus: a11y_id,
            window: use_try_consume::<crate::window::Window>(),
            undo: crate::undo::use_undo(),
            preview: {
                let target = preview_target.clone();
                EventHandler::new(move |()| {
                    let shared = target.borrow().as_ref().and_then(WeakShared::upgrade);
                    if let Some(shared) = shared {
                        super::preview::toggle(&shared);
                    }
                })
            },
        };
        let placed = use_hook(|| Rc::new(RefCell::new(None::<super::arrange::Placed>)));
        let shared = use_hook(|| {
            Shared(Rc::new(RefCell::new(Rc::new(Ctx {
                rows: Rows {
                    listing: self.listing.clone(),
                    order: self.order.clone(),
                },
                env: env.clone(),
                multiple: self.multiple,
                folders_only: self.folders_only,
                on_pick: self.on_pick.clone(),
                gestures,
                press,
                pinch,
                zoom,
                scroll,
                focus: a11y_id,
                viewport,
                lattice: lattice.clone(),
                zoom_seen: zoom_seen.clone(),
                last_click,
                thumbnails: self.thumbnails,
                recent,
                on_search: self.on_search.clone(),
                home: home.clone(),
                wants: wants.clone(),
                pane,
                pane_keys,
                pane_row,
                placed: placed.clone(),
                arranged: self.arranged.clone(),
            }))))
        });
        shared.set(Ctx {
            rows: Rows {
                listing: self.listing.clone(),
                order: self.order.clone(),
            },
            env: env.clone(),
            multiple: self.multiple,
            folders_only: self.folders_only,
            on_pick: self.on_pick.clone(),
            gestures,
            press,
            pinch,
            zoom,
            scroll,
            focus: a11y_id,
            viewport,
            lattice: lattice.clone(),
            zoom_seen: zoom_seen.clone(),
            last_click,
            thumbnails: self.thumbnails,
            recent,
            on_search: self.on_search.clone(),
            home: home.clone(),
            wants: wants.clone(),
            pane,
            pane_keys,
            pane_row,
            placed: placed.clone(),
            arranged: self.arranged.clone(),
        });
        *preview_target.borrow_mut() = Some(shared.downgrade());
        // Files from other windows and programs: onto a folder row, or into
        // the folder shown. The Files app only (its host shares a FileDrag);
        // the chooser picks files, it does not take them.
        let drops = use_drop_target(
            DropTarget::new()
                .accepts([Format::Uris])
                .enabled(gestures.session.is_some())
                .preferred(|info: DragInfo| {
                    let held = crate::input::held_modifiers();
                    if held.contains(Modifiers::CONTROL) {
                        DragAction::Copy
                    } else if held.contains(Modifiers::SHIFT) || info.local {
                        DragAction::Move
                    } else {
                        DragAction::Copy
                    }
                })
                .accept_if({
                    let shared = shared.clone();
                    move |info: DragInfo| shared.get().drop_folder(info.position).is_some()
                })
                .spring_loaded(SPRING_DELAY, {
                    let shared = shared.clone();
                    move |info: DragInfo| shared.get().spring_open(info.position)
                })
                .on_drop({
                    let shared = shared.clone();
                    move |dropped: Dropped| shared.get().drop_files(&dropped)
                }),
        );
        drops.set_area(*viewport.read());
        // The row a drag from outside marked is cleared when it leaves.
        use_side_effect(move || {
            if !drops.is_targeted() && gestures.drag.peek().is_none() {
                let mut over = gestures.over;
                over.set_if_modified(None);
            }
        });
        let drop_here = drops.is_targeted() && gestures.over.read().is_none();
        // A file shown in its folder (from a search) is selected, and may be
        // out of view: keep the selected row in view as it changes.
        let cursor_path = selection.read().cursor().map(Path::to_path_buf);
        use_side_effect_with_deps(&cursor_path, {
            let shared = shared.clone();
            move |path: &Option<PathBuf>| {
                if path.is_none() {
                    return;
                }
                let shared = shared.clone();
                spawn(async move {
                    let ctx = shared.get();
                    if let Some(row) = ctx.cursor_row() {
                        ctx.reveal(row);
                    }
                });
            }
        });

        // A toolbar button asked for a new folder.
        let seen = use_hook(|| {
            Rc::new(Cell::new(
                self.new_folder.map_or(0, |trigger| *trigger.peek()),
            ))
        });
        if let Some(trigger) = self.new_folder {
            let wanted = *trigger.read();
            if seen.get() != wanted {
                seen.set(wanted);
                let shared = shared.clone();
                spawn(async move {
                    let ctx = shared.get();
                    let selected = ctx.selected_owned();
                    actions::run(&ctx.env, &selected, Command::NewFolder);
                });
            }
        }

        // The sidebar's Empty Trash asked: this view does it (and says so in
        // its own status line), unless another view of the window already has.
        let empty_request = try_consume_root_context::<actions::EmptyTrashRequest>();
        let empty_seen = use_hook(|| {
            Rc::new(Cell::new(
                empty_request.map_or(0, |request| *request.0.peek()),
            ))
        });
        if let Some(request) = empty_request {
            let wanted = *request.0.read();
            if empty_seen.get() != wanted {
                empty_seen.set(wanted);
                if actions::claim_empty_trash(wanted) {
                    let shared = shared.clone();
                    spawn(async move {
                        let ctx = shared.get();
                        actions::run(&ctx.env, &[], Command::EmptyTrash);
                    });
                }
            }
        }

        // Files from another program dropped on a sidebar place: this view
        // moves or copies them, as it does a drop on one of its folders.
        let outside_seen = use_hook(|| {
            Rc::new(Cell::new(
                gestures.session.map_or(0, |drag| drag.outside_seen()),
            ))
        });
        if let Some(dropped) = gestures.session.and_then(|drag| drag.outside())
            && outside_seen.get() != dropped.id
        {
            outside_seen.set(dropped.id);
            let shared = shared.clone();
            spawn(async move {
                let ctx = shared.get();
                let selected = ctx.selected_owned();
                actions::run(
                    &ctx.env,
                    &selected,
                    Command::MoveInto {
                        paths: dropped.paths,
                        dest: dropped.dest,
                        copy: dropped.copy,
                    },
                );
            });
        }

        // A list in a closing popup or dialog takes no focus: the exit hands
        // it back to the opener, and a late request would pull it away first.
        let closing = closing_scope();
        let closing_now = move || closing.as_ref().is_some_and(|closing| *closing.peek());
        let focus_seen =
            use_hook(|| Rc::new(Cell::new(self.focus.map_or(0, |trigger| *trigger.peek()))));
        if let Some(trigger) = self.focus {
            let wanted = *trigger.read();
            if focus_seen.get() != wanted {
                focus_seen.set(wanted);
                spawn(async move {
                    if !closing_now() {
                        a11y_id.request_focus();
                    }
                });
            }
        }
        // Sorting by size or date on a drive that is only read for the rows in
        // view needs every entry's size and date.
        let stat_all = {
            let wants = wants.clone();
            let needs = matches!(self.sort.key, SortKey::Size | SortKey::Modified)
                && !self.listing.mount.thumbnails()
                && self.listing.complete;
            move || {
                if needs {
                    wants.stat_all();
                }
            }
        };
        use_side_effect_with_deps(
            &(
                self.sort.key,
                self.listing.complete,
                self.listing.path.clone(),
            ),
            move |_| stat_all(),
        );
        let autofocus = self.autofocus;
        // Taken when autofocus turns on, not on every render: a re-render
        // while a popup closes must not pull focus off the control it chose.
        use_side_effect_with_deps(&autofocus, move |&autofocus: &bool| {
            if autofocus && !closing_now() {
                a11y_id.request_focus();
            }
        });

        let px = zoom.px();
        let grid = kind_of(px) == ViewKind::Grid;
        let compact_list = compact && !grid;
        let with_header = !grid && !compact && self.arranged.is_none();
        let header = with_header.then(|| {
            let row_width = viewport.read().width() - 2.0 * row_padding();
            let plan = plan_in(&layout.read(), f32::from(px), row_width, column_set);
            let measure_shared = shared.clone();
            let menu_shared = shared.clone();
            let on_sort = self.on_sort.clone();
            Element::from(
                ColumnHeaders::new(layout, plan, self.sort)
                    .icon_px(f32::from(px))
                    .on_sort(move |key: SortKey| on_sort.call(key))
                    .on_menu(move |at: (f32, f32)| menu_shared.get().header_menu(at))
                    .fit(Rc::new(move |column| {
                        super::file_list::widest(&measure_shared.get(), column)
                    })),
            )
        });

        let on_key_down = {
            let shared = shared.clone();
            let typed = typed.clone();
            move |event: Event<KeyboardEventData>| {
                let ctx = shared.get();
                // Space opens Quick Look, unless a word is being typed.
                let typing = typed.borrow().is_active(crate::clock::now());
                if super::preview::wants_open(&ctx, &event, typing) {
                    super::preview::toggle(&shared);
                    event.stop_propagation();
                    return;
                }
                if super::preview::wants_pane(&ctx, &event, typing) {
                    super::preview::toggle_pane(&shared);
                    event.stop_propagation();
                    return;
                }
                if ctx.common_key(&event, &typed) {
                    event.stop_propagation();
                    return;
                }
                let handled = if ctx.arranged.is_some() {
                    super::arrange::navigate(&ctx, &event, direction)
                } else if ctx.zoom.kind() == ViewKind::Grid {
                    super::file_grid::navigate(&ctx, &event, direction)
                } else {
                    super::file_list::navigate(&ctx, &event)
                };
                if handled {
                    event.stop_propagation();
                }
            }
        };

        let body: Element = if self.order.is_empty() {
            lattice.set(None);
            *placed.borrow_mut() = None;
            rect()
                .tw(&tokens, &[w_full(), h_full(), center()])
                .on_sized(move |event: Event<SizedEventData>| {
                    let mut viewport = viewport;
                    viewport.set_if_modified(event.area);
                })
                .maybe_child(self.placeholder.clone())
                .into()
        } else if let Some(arrangement) = self.arranged.clone() {
            super::arrange::DesktopCanvas {
                shared: shared.clone(),
                rows: rows.clone(),
                icon_px: px,
                arrangement,
            }
            .into()
        } else if grid {
            GridView {
                shared: shared.clone(),
                rows: rows.clone(),
                icon_px: px,
            }
            .into()
        } else {
            ListView {
                shared: shared.clone(),
                rows: rows.clone(),
                icon_px: px,
                layout: layout.read().clone(),
                compact: compact_list,
            }
            .into()
        };

        // The free space of the drive the folder is on, for the status bar:
        // asked on the pool, and only of a drive that answers at once (not a
        // share, not a disc). Asked again when the folder's count changes, so
        // a copy into it is reflected.
        let docked = self.status_bar;
        let free = crate::task::use_resource(
            (docked && !self.listing.recent && self.listing.mount.thumbnails())
                .then(|| (self.listing.path.clone(), self.listing.entries.len())),
            free_space_of,
        );
        let mut info = status_info(self, &shared.get());
        info.free = free.with(|resource| resource.value().copied().flatten());
        let area = rect()
            .tw(&tokens, &[w_full(), h_flex()])
            .on_sized(move |event: Event<SizedEventData>| {
                let mut origin = origin;
                origin.set_if_modified(event.area);
            })
            .on_wheel({
                let shared = shared.clone();
                move |event: Event<WheelEventData>| {
                    if event.phase.is_end() || shared.get().arranged.is_some() {
                        return;
                    }
                    let ctx = shared.get();
                    ctx.zoom.wheel(&event);
                }
            })
            .on_touch_start({
                let shared = shared.clone();
                move |event: Event<TouchEventData>| shared.get().pinch.start(&event)
            })
            .on_touch_move({
                let shared = shared.clone();
                move |event: Event<TouchEventData>| {
                    shared.get().pinch.moved(&event);
                }
            })
            .on_touch_end({
                let shared = shared.clone();
                move |event: Event<TouchEventData>| shared.get().pinch.end(&event)
            })
            .on_touch_cancel({
                let shared = shared.clone();
                move |event: Event<TouchEventData>| shared.get().pinch.end(&event)
            })
            .on_pointer_down({
                let shared = shared.clone();
                move |event: Event<PointerEventData>| shared.get().background_pointer_down(&event)
            })
            .on_global_pointer_move({
                let shared = shared.clone();
                move |event: Event<PointerEventData>| shared.get().pointer_moved(&event)
            })
            .on_global_pointer_up({
                let shared = shared.clone();
                move |_: Event<PointerEventData>| shared.get().pointer_up()
            })
            .child(body)
            .child(BandOverlay {
                band: gestures.band,
                scroll,
            })
            .child(HoverCard {
                shared: shared.clone(),
                rows: rows.clone(),
                origin,
            })
            .maybe_child(self.arranged.is_none().then(|| zoom_hud(zoom)))
            .maybe_child(
                (!docked && self.arranged.is_none()).then(|| status_line(info.clone(), ui)),
            );

        let view = rect()
            .component("FileView")
            .a11y_id(a11y_id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::List)
            .a11y_alt(tr!("ui-files-a11y-files"))
            .tw(
                &tokens,
                &[
                    flex_col(),
                    grow_children(),
                    w_full(),
                    h_full(),
                    rounded_on(Radius::Window, self.corners, 0.0),
                ],
            )
            .on_key_down(on_key_down)
            // A drag from outside over the folder itself, not a row.
            .maybe(drop_here, |view| {
                view.tw(&tokens, &[border(Line::Ring(Paint::Accent))])
            })
            .maybe_child(header)
            .child(area)
            .maybe_child(docked.then(|| status_bar(info, ui)))
            .child(DragChip {
                drag: gestures.drag,
                pointer: gestures.pointer,
                origin,
            })
            // The view fills its pane up to the window's edge, so the ring is
            // drawn inside it: outside, the window would cut it off. It takes
            // the view's own painted corners.
            .maybe(self.arranged.is_none(), |view| {
                view.focusable_inside(focus())
            });
        // What the view does, for the main menu, the palette and the
        // shortcuts sheet while it has the focus. Its own key handler above
        // answers the keys.
        let commands = view_commands(&shared);
        // The list and, at its right edge, the docked preview pane. The pane
        // is always mounted so its slide has a state to start from.
        rect()
            .tw(&tokens, &[flex_row(), grow_children(), w_full(), h_full()])
            .on_sized(move |event: Event<SizedEventData>| {
                let mut pane_row = pane_row;
                pane_row.set_if_modified(event.area);
            })
            .child(
                rect().tw(&tokens, &[w_flex(), h_full()]).child(
                    crate::commands::command_scope(tr!("ui-files-a11y-file-list"), commands, view)
                        .fill(),
                ),
            )
            .child(super::preview::dock(&shared, *pane_row.read()))
    }
}

/// The file view's commands as the selection stands: what its keys do, by
/// menu. A command the view cannot do here (the chooser changes no files) is
/// left out; one that needs a selection is dimmed without one. Whether there
/// is something to paste or a tool to pack with is asked when the command
/// runs, as the context menu asks when it opens.
fn view_commands(shared: &Shared) -> Vec<crate::commands::Command> {
    use crate::commands::{Command as Cmd, CommandGroup};
    let ctx = shared.get();
    let env = &ctx.env;
    let facts = {
        let selected = ctx.selected_refs();
        actions::Facts {
            caps: env.caps,
            in_folder: env.folder.is_some(),
            selected: selected.len(),
            folders: selected.iter().filter(|entry| entry.is_dir()).count(),
            can_paste: true,
            bookmarked: false,
            extractable: selected.len() == 1,
            can_compress: true,
            shown: env.order.len(),
            undo: None,
            trash: actions::TrashView::of(env.folder.as_deref()),
        }
    };
    let item = |id: &str, title: &str, command: Command, group: CommandGroup, section: &str| {
        if command.changes_files() && !env.caps.modify {
            return None;
        }
        let enabled = actions::availability(&facts, &command).is_enabled();
        let keys = actions::shortcut(&command);
        let shared = shared.clone();
        let mut made = Cmd::new(id, title, move |_| {
            let ctx = shared.get();
            let selected = ctx.selected_owned();
            match actions::available(&ctx.env, &selected, &command) {
                actions::Availability::Enabled => {
                    actions::run(&ctx.env, &selected, command.clone())
                }
                actions::Availability::Disabled(why) => {
                    actions::notify(ctx.env.ui, crate::i18n::text(why), false)
                }
                actions::Availability::Hidden => {}
            }
        })
        .enabled(enabled)
        .group(group)
        .section(section)
        .keys_handled_by_view();
        if let Some(keys) = keys {
            made = made.shortcut(keys);
        }
        Some(made)
    };
    let view = |id: &str, title: &str, keys: &str, kind: ViewKind| {
        let zoom = ctx.zoom;
        Cmd::new(id, title, move |_| zoom.show(kind))
            .shortcut(keys)
            .checked(zoom.kind() == kind)
            .group(CommandGroup::View)
            .section("kind")
            .keys_handled_by_view()
    };
    use CommandGroup::{Edit, File, View};
    let mut commands: Vec<Cmd> = [
        item(
            "files.new-folder",
            &tr!("ui-files-cmd-new-folder"),
            Command::NewFolder,
            File,
            "new",
        ),
        item(
            "files.duplicate",
            &tr!("ui-files-cmd-duplicate"),
            Command::Duplicate,
            File,
            "change",
        ),
        item(
            "files.rename",
            &tr!("ui-files-cmd-rename"),
            Command::Rename,
            File,
            "change",
        ),
        item(
            "files.compress",
            &tr!("ui-files-cmd-compress"),
            Command::Compress,
            File,
            "archive",
        ),
        item(
            "files.extract-to",
            &tr!("ui-files-cmd-extract-to"),
            Command::ExtractTo,
            File,
            "archive",
        ),
        item(
            "files.trash",
            &tr!("ui-files-cmd-move-to-trash"),
            Command::Trash,
            File,
            "delete",
        ),
        item(
            "files.delete",
            &tr!("ui-files-cmd-delete-permanently"),
            Command::DeletePermanently,
            File,
            "delete",
        )
        .map(Cmd::destructive),
        item(
            "files.properties",
            &tr!("ui-files-cmd-properties"),
            Command::Properties,
            File,
            "info",
        ),
        item(
            "files.cut",
            &tr!("ui-files-cmd-cut"),
            Command::Cut,
            Edit,
            "clipboard",
        ),
        item(
            "files.copy",
            &tr!("ui-files-cmd-copy"),
            Command::Copy,
            Edit,
            "clipboard",
        ),
        item(
            "files.paste",
            &tr!("ui-files-cmd-paste"),
            Command::Paste,
            Edit,
            "clipboard",
        ),
        item(
            "files.copy-path",
            &tr!("ui-files-cmd-copy-path"),
            Command::CopyPath,
            Edit,
            "clipboard",
        ),
        item(
            "files.select-all",
            &tr!("ui-files-cmd-select-all"),
            Command::SelectAll,
            Edit,
            "select",
        ),
        item(
            "files.invert",
            &tr!("ui-files-cmd-invert-selection"),
            Command::InvertSelection,
            Edit,
            "select",
        ),
        item(
            "files.preview",
            &tr!("ui-files-cmd-preview"),
            Command::Preview,
            View,
            "preview",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    commands.extend([
        Cmd::key_hint(
            "files.type-select",
            tr!("ui-files-cmd-select-by-name"),
            tr!("ui-files-cmd-type-a-name"),
        )
        .group(Edit)
        .section("select"),
        view(
            "files.as-list",
            &tr!("ui-files-cmd-show-as-list"),
            "Ctrl+1",
            ViewKind::List,
        ),
        view(
            "files.as-grid",
            &tr!("ui-files-cmd-show-as-grid"),
            "Ctrl+2",
            ViewKind::Grid,
        ),
        Cmd::key_hint(
            "files.zoom",
            tr!("ui-files-cmd-zoom"),
            "Ctrl+Plus, Ctrl+Minus, Ctrl+0",
        )
        .group(View)
        .section("zoom"),
        Cmd::key_hint("files.sort", tr!("ui-files-cmd-sort-by"), "Ctrl+Alt+1 to 4")
            .group(View)
            .section("sort"),
        Cmd::key_hint(
            "files.sort-reverse",
            tr!("ui-files-cmd-reverse-order"),
            "Ctrl+Alt+R",
        )
        .group(View)
        .section("sort"),
    ]);
    commands
}

/// The Trash's own columns when `folder` is the Trash itself (the `files`
/// folder of a bin, whose entries are the items); otherwise an ordinary
/// folder's, with a Location column when `with_location`.
fn trash_columns_or(with_location: bool, folder: &Option<PathBuf>) -> ColumnSet {
    if actions::TrashView::of(folder.as_deref()) == actions::TrashView::Root {
        ColumnSet::Trash
    } else {
        ColumnSet::from(with_location)
    }
}

/// The free space of the drive a folder is on, for the status bar. `None`
/// asks nothing.
fn free_space_of(at: Option<(PathBuf, usize)>) -> Result<Option<u64>, String> {
    Ok(at.and_then(|(path, _)| bingux_files::mounts::free_space(&path)))
}

/// What the status line says about the view.
fn status_info(view: &FileView, ctx: &Ctx) -> StatusInfo {
    let selected = ctx.selected_refs();
    let selected_bytes = selected
        .iter()
        .filter(|entry| !entry.is_dir())
        .map(|entry| entry.size)
        .sum();
    // One link selected: the pill says where it leads. `readlink` does not
    // touch the target, so a stalled mount cannot hold the pill.
    let link = match selected.as_slice() {
        [one] if one.symlink => std::fs::read_link(&one.path)
            .ok()
            .map(|target| target.to_string_lossy().into_owned()),
        _ => None,
    };
    StatusInfo {
        link,
        shown: view.order.len(),
        total_listed: view.listing.entries.len(),
        selected: selected.len(),
        selected_bytes,
        loading: false,
        trash: actions::TrashView::of(
            (!view.listing.recent).then_some(view.listing.path.as_path()),
        ) != actions::TrashView::No,
        complete: true,
        unresponsive: false,
        stopped: view.listing.stopped,
        free: None,
    }
}

// ---------------------------------------------------------------------------
// Overlays
// ---------------------------------------------------------------------------

/// The rubber band, drawn over the content.
#[derive(Clone, PartialEq)]
struct BandOverlay {
    band: State<Option<Band>>,
    scroll: ScrollController,
}

impl Component for BandOverlay {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let band = self.band.read().clone();
        let Some(band) = band.filter(|band| band.moved) else {
            return rect().interactive(false).into_element();
        };
        let scroll = <(i32, i32)>::from(self.scroll).1 as f32;
        let span = Span::between(band.start, band.current);
        rect()
            .interactive(false)
            .layer(crate::layers::VIEW_CARD)
            .position(Position::new_absolute().left(span.x0).top(span.y0 + scroll))
            .width(Size::px(span.x1 - span.x0))
            .height(Size::px(span.y1 - span.y0))
            .tw(
                &tokens,
                &[
                    bg(Paint::AccentSoft),
                    border(Line::Stroke(Dim::Hairline, Paint::Accent)),
                ],
            )
            .into_element()
    }
}

/// The files being dragged, beside the pointer.
#[derive(Clone, PartialEq)]
struct DragChip {
    drag: State<Option<Drag>>,
    pointer: State<(f32, f32)>,
    origin: State<Area>,
}

impl Component for DragChip {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let drag = self.drag.read().clone();
        let Some(drag) = drag else {
            return rect().interactive(false).into_element();
        };
        let at = *self.pointer.read();
        let origin = *self.origin.read();
        let copy = crate::input::held_modifiers().contains(Modifiers::CONTROL);
        let drag_icon = drag.icon;
        let label = if copy {
            format!("{} {}", tr!("ui-files-drag-copy"), drag.label)
        } else {
            drag.label
        };
        rect()
            .interactive(false)
            .layer(crate::layers::VIEW_CARD)
            .position(
                Position::new_absolute()
                    .left(at.0 - origin.min_x() + S4.px())
                    .top(at.1 - origin.min_y() + S4.px()),
            )
            .tw(&tokens, TOOLTIP)
            .tw(
                &tokens,
                &[border(Line::Stroke(Dim::Hairline, Paint::FloatingOutline))],
            )
            .child(
                rect()
                    .tw_layout(&[flex_row(), items(Align::Center), gap(S1)])
                    .maybe_child(
                        drag_icon
                            .map(|icon| file_icon_view_floating(&tokens, &icon, IconSize::Control)),
                    )
                    .child(
                        BODY.in_ink(Ink::OnFloating)
                            .label(&tokens, label)
                            .max_lines(1),
                    ),
            )
            .into_element()
    }
}
