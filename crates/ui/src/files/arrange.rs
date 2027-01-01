//! Files on a free grid: the desktop arrangement of the file view.
//!
//! A folder in the Files app is a list or a grid whose tiles flow in the order of the sort. A desktop is the same files with the
//! same tiles, but each one stays where its owner put it: the screen is a lattice of cells the size of a tile, a file has a cell,
//! and dragging a file moves it to another cell. [`Arrangement`] is what a host gives [`FileView::arranged`](super::FileView::arranged)
//! to get that: the cells it remembers, and what to tell it when the view puts files in cells it did not know.
//!
//! The tiles are the grid's own ([`Tile`](super::file_grid::Tile)), with the same metrics, so a file on the desktop is drawn as the
//! Files app draws it in its icon view. Selection, the rubber band, keyboard navigation, rename, the trash and the item menu are
//! the view's too; only where a tile is differs, and so these parts of the view ask [`Placed`] instead of the regular lattice:
//! which tile is under a point, which tiles a band covers, where the arrow keys go, and where dropped tiles land.
//!
//! The empty desktop has no menu of the view's: the host owns it ([`Arrangement::on_background_menu`]), as the shell's wallpaper
//! owns the desktop menu.
//!
//! # Cells
//!
//! A cell is `(column, line)`, counted from the top left, `TILE_GAP` clear of the edges. A file with no cell of its own is put in
//! the first free cell going down the first column, then the next, and reported through
//! [`Arrangement::on_place`] once the folder is read whole, so the host can remember it. A remembered cell that no longer fits
//! (the screen is smaller) or is taken by an earlier file shows the file in the nearest free cell without forgetting the cell.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use freya::prelude::*;

use super::file_grid::{Metrics, Tile};
use super::interaction::{Lattice, Span};
use super::view::{Ctx, Rows, Shared};
use super::zoom::bucket_px;
use crate::component::ComponentName;
use crate::controls::direction::Direction;
use crate::style::*;

/// A cell of the desktop: column and line, from the top left.
pub type Cell = (u32, u32);

/// An application the desktop shows by its own name and icon rather than as a file: a `.desktop` launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launcher {
    /// The name the launcher gives the application (`Name=`).
    pub name: String,
    /// The icon name or path (`Icon=`).
    pub icon: String,
}

/// How the desktop is arranged: see the module documentation.
#[derive(Clone, PartialEq)]
pub struct Arrangement {
    pub(super) cells: Arc<BTreeMap<String, Cell>>,
    pub(super) launchers: Arc<HashMap<PathBuf, Launcher>>,
    pub(super) on_place: EventHandler<Vec<(String, Cell)>>,
    pub(super) on_background_menu: EventHandler<(f32, f32)>,
}

impl Arrangement {
    /// An arrangement with the cells files were left in, by file name.
    pub fn new(cells: Arc<BTreeMap<String, Cell>>) -> Self {
        Arrangement {
            cells,
            launchers: Arc::new(HashMap::new()),
            on_place: EventHandler::new(|_: Vec<(String, Cell)>| {}),
            on_background_menu: EventHandler::new(|_: (f32, f32)| {}),
        }
    }

    /// The files that are applications, by path.
    pub fn launchers(mut self, launchers: Arc<HashMap<PathBuf, Launcher>>) -> Self {
        self.launchers = launchers;
        self
    }

    /// Called with the files the view moved to a cell (a drag), and with the files it put in a cell of its own choosing the
    /// first time it saw them. The host remembers them and gives them back as `cells`.
    pub fn on_place(mut self, handler: impl Into<EventHandler<Vec<(String, Cell)>>>) -> Self {
        self.on_place = handler.into();
        self
    }

    /// Called with the window point where the person asked for the menu of the empty desktop (a right press, or the menu key).
    pub fn on_background_menu(mut self, handler: impl Into<EventHandler<(f32, f32)>>) -> Self {
        self.on_background_menu = handler.into();
        self
    }

    pub(super) fn launcher(&self, path: &Path) -> Option<&Launcher> {
        self.launchers.get(path)
    }
}

/// The room around the tiles: the grid's own gap.
const MARGIN: f32 = super::zoom::TILE_GAP;

/// Where the tiles of a view sit now, in content coordinates, as of the latest render.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    pub lattice: Lattice,
    /// The cell of each row.
    pub cells: Vec<(usize, usize)>,
    /// The cells across and down that fit.
    pub grid: (usize, usize),
}

/// A direction of the arrow keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Left,
    Right,
    Up,
    Down,
}

impl Placed {
    fn pitch(&self) -> (f32, f32) {
        (
            self.lattice.item_w + self.lattice.gap_x,
            self.lattice.item_h + self.lattice.gap_y,
        )
    }

    /// The top left of `row`'s tile.
    pub fn origin(&self, row: usize) -> (f32, f32) {
        let (column, line) = self.cells.get(row).copied().unwrap_or((0, 0));
        self.origin_of((column, line))
    }

    fn origin_of(&self, cell: (usize, usize)) -> (f32, f32) {
        let (px, py) = self.pitch();
        (
            self.lattice.pad_x + cell.0 as f32 * px,
            self.lattice.pad_y + cell.1 as f32 * py,
        )
    }

    fn span(&self, row: usize) -> Span {
        let (x, y) = self.origin(row);
        Span {
            x0: x,
            y0: y,
            x1: x + self.lattice.item_w,
            y1: y + self.lattice.item_h,
        }
    }

    /// The rows whose tile a band touches, in order.
    pub fn rows_in(&self, band: Span) -> Vec<usize> {
        (0..self.cells.len())
            .filter(|row| {
                let tile = self.span(*row);
                tile.x0 < band.x1 && tile.x1 > band.x0 && tile.y0 < band.y1 && tile.y1 > band.y0
            })
            .collect()
    }

    /// The row whose tile holds `point`.
    pub fn row_at(&self, point: (f32, f32)) -> Option<usize> {
        (0..self.cells.len()).find(|row| {
            let tile = self.span(*row);
            point.0 >= tile.x0 && point.0 < tile.x1 && point.1 >= tile.y0 && point.1 < tile.y1
        })
    }

    /// The row an arrow key goes to from `from`: the nearest tile on that side, preferring the one straighter ahead.
    pub fn step(&self, from: usize, key: Step) -> Option<usize> {
        let (fx, fy) = self.origin(from);
        let mut best: Option<(f32, usize)> = None;
        for row in (0..self.cells.len()).filter(|row| *row != from) {
            let (x, y) = self.origin(row);
            let (along, across) = match key {
                Step::Right => (x - fx, (y - fy).abs()),
                Step::Left => (fx - x, (y - fy).abs()),
                Step::Down => (y - fy, (x - fx).abs()),
                Step::Up => (fy - y, (x - fx).abs()),
            };
            if along <= 0.5 {
                continue;
            }
            let score = along + 2.0 * across;
            if best.is_none_or(|(least, _)| score < least) {
                best = Some((score, row));
            }
        }
        best.map(|(_, row)| row)
    }

    /// The cells `moving` rows go to when they are dragged `delta` cells: the group is held inside the grid, and a tile whose cell
    /// another file holds takes the nearest free one.
    pub fn moved(&self, moving: &[usize], delta: (i32, i32)) -> Vec<(usize, (usize, usize))> {
        if moving.is_empty() {
            return Vec::new();
        }
        let (columns, lines) = (self.grid.0 as i32, self.grid.1 as i32);
        let cell = |row: usize| {
            let (column, line) = self.cells[row];
            (column as i32, line as i32)
        };
        // Held inside the grid as a group, so the tiles keep their places among themselves.
        let low = (
            moving.iter().map(|row| cell(*row).0).min().unwrap_or(0),
            moving.iter().map(|row| cell(*row).1).min().unwrap_or(0),
        );
        let high = (
            moving.iter().map(|row| cell(*row).0).max().unwrap_or(0),
            moving.iter().map(|row| cell(*row).1).max().unwrap_or(0),
        );
        let delta = (
            delta.0.clamp(-low.0, (columns - 1 - high.0).max(-low.0)),
            delta.1.clamp(-low.1, (lines - 1 - high.1).max(-low.1)),
        );
        let mut taken: HashSet<(i32, i32)> = (0..self.cells.len())
            .filter(|row| !moving.contains(row))
            .map(cell)
            .collect();
        let mut placed = Vec::with_capacity(moving.len());
        for row in moving {
            let (column, line) = cell(*row);
            let want = (column + delta.0, line + delta.1);
            let at = nearest_free(want, &taken, (columns, lines));
            taken.insert(at);
            placed.push((*row, (at.0 as usize, at.1 as usize)));
        }
        placed
    }

    /// The cell a tile dragged by `delta` pixels from `row` is nearest to, as whole cells.
    pub fn cells_for(&self, delta: (f32, f32)) -> (i32, i32) {
        let (px, py) = self.pitch();
        (
            (delta.0 / px.max(1.0)).round() as i32,
            (delta.1 / py.max(1.0)).round() as i32,
        )
    }
}

/// The free cell nearest `want` inside `grid`, `want` itself when it is free.
fn nearest_free(want: (i32, i32), taken: &HashSet<(i32, i32)>, grid: (i32, i32)) -> (i32, i32) {
    let inside =
        |cell: (i32, i32)| cell.0 >= 0 && cell.1 >= 0 && cell.0 < grid.0 && cell.1 < grid.1;
    let want = (want.0.clamp(0, grid.0 - 1), want.1.clamp(0, grid.1 - 1));
    if !taken.contains(&want) {
        return want;
    }
    let mut best: Option<((i32, i32), i32)> = None;
    for column in 0..grid.0 {
        for line in 0..grid.1 {
            let cell = (column, line);
            if !inside(cell) || taken.contains(&cell) {
                continue;
            }
            let distance = (column - want.0).pow(2) + (line - want.1).pow(2);
            if best.is_none_or(|(_, least)| distance < least) {
                best = Some((cell, distance));
            }
        }
    }
    // A full grid stacks the tile where it was wanted.
    best.map_or(want, |(cell, _)| cell)
}

/// The cell of each file of `names`: its remembered cell when that is inside `grid` and free, else the first free cell going down
/// the columns. The second value says which of the files had no remembered cell.
pub(super) fn place(
    names: &[&str],
    remembered: &BTreeMap<String, Cell>,
    grid: (usize, usize),
) -> (Vec<(usize, usize)>, Vec<bool>) {
    let (columns, lines) = (grid.0.max(1), grid.1.max(1));
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    let mut cells: Vec<Option<(usize, usize)>> = vec![None; names.len()];
    let mut fresh = vec![false; names.len()];
    for (row, name) in names.iter().enumerate() {
        match remembered.get(*name) {
            Some(&(column, line)) => {
                let cell = (column as usize, line as usize);
                if cell.0 < columns && cell.1 < lines && taken.insert(cell) {
                    cells[row] = Some(cell);
                }
            }
            None => fresh[row] = true,
        }
    }
    let mut free = (0..columns).flat_map(|column| (0..lines).map(move |line| (column, line)));
    let mut next_free = |taken: &mut HashSet<(usize, usize)>| {
        let cell = free.by_ref().find(|cell| !taken.contains(cell));
        if let Some(cell) = cell {
            taken.insert(cell);
        }
        cell
    };
    let mut resolved = Vec::with_capacity(names.len());
    for cell in cells {
        resolved.push(match cell {
            Some(cell) => cell,
            // More files than cells: the last cell holds the rest, one over another.
            None => next_free(&mut taken).unwrap_or((columns - 1, lines - 1)),
        });
    }
    (resolved, fresh)
}

/// The keys of the arranged view that move the cursor. Returns true when used.
pub(super) fn navigate(ctx: &Ctx, event: &Event<KeyboardEventData>, direction: Direction) -> bool {
    let count = ctx.rows.len();
    if count == 0 {
        return false;
    }
    let extend = event.modifiers.contains(Modifiers::SHIFT);
    let key = direction.reading_key(&event.key);
    let from = ctx.cursor_row();
    let target = {
        let placed = ctx.placed.borrow();
        let Some(placed) = placed.as_ref() else {
            return false;
        };
        let step = match &key {
            Key::Named(NamedKey::ArrowRight) => Some(Step::Right),
            Key::Named(NamedKey::ArrowLeft) => Some(Step::Left),
            Key::Named(NamedKey::ArrowDown) => Some(Step::Down),
            Key::Named(NamedKey::ArrowUp) => Some(Step::Up),
            Key::Named(NamedKey::Home) => return go_first(ctx, extend, placed, false),
            Key::Named(NamedKey::End) => return go_first(ctx, extend, placed, true),
            _ => return false,
        };
        let Some(step) = step else {
            return false;
        };
        match from {
            // From nothing the first or the last tile in reading order.
            None => reading_order(placed)
                .get(if matches!(step, Step::Left | Step::Up) {
                    count - 1
                } else {
                    0
                })
                .copied(),
            Some(from) => placed.step(from, step).or(Some(from)),
        }
    };
    if let Some(target) = target
        && ctx.selectable(ctx.rows.entry(target))
    {
        ctx.go_to(target, extend);
    }
    true
}

/// The rows from the top left, down each column in turn.
fn reading_order(placed: &Placed) -> Vec<usize> {
    let mut rows: Vec<usize> = (0..placed.cells.len()).collect();
    rows.sort_by_key(|row| {
        let (column, line) = placed.cells[*row];
        (column, line)
    });
    rows
}

fn go_first(ctx: &Ctx, extend: bool, placed: &Placed, last: bool) -> bool {
    let order = reading_order(placed);
    let target = if last { order.last() } else { order.first() };
    if let Some(&target) = target
        && ctx.selectable(ctx.rows.entry(target))
    {
        ctx.go_to(target, extend);
    }
    true
}

/// The tiles of an arranged folder, each at its cell. Mounted by the file view in place of the list or the grid.
#[derive(PartialEq)]
pub(super) struct DesktopCanvas {
    pub shared: Shared,
    pub rows: Rows,
    pub icon_px: u16,
    pub arrangement: Arrangement,
}
/// The tiles' measures at `icon_px` on a desktop `width` by `height` logical pixels, and how many lines of cells fit.
/// `columns` of the result is how many cells fit across.
fn grid_for(width: f32, height: f32, icon_px: u16) -> (Metrics, usize) {
    let metrics = Metrics::new(width, icon_px, Dim::Box7.px(), S1.px());
    let columns =
        (((width - 2.0 * MARGIN + metrics.gap) / (metrics.tile + metrics.gap)) as usize).max(1);
    let lines = (((height - 2.0 * MARGIN + metrics.gap) / (metrics.tile_height + metrics.gap))
        as usize)
        .max(1);
    (Metrics { columns, ..metrics }, lines)
}

/// The cell of a desktop `size` logical pixels across and down, with icons of `icon_px`, that a point `at` (in the same
/// pixels, from the desktop's top left) is in or nearest: where a host puts a file that was dropped there.
pub fn cell_at(icon_px: u16, size: (f32, f32), at: (f32, f32)) -> Cell {
    let (metrics, lines) = grid_for(size.0, size.1, icon_px);
    let column = ((at.0 - MARGIN) / (metrics.tile + metrics.gap))
        .floor()
        .max(0.0) as usize;
    let line = ((at.1 - MARGIN) / (metrics.tile_height + metrics.gap))
        .floor()
        .max(0.0) as usize;
    (
        column.min(metrics.columns - 1) as u32,
        line.min(lines - 1) as u32,
    )
}

impl Component for DesktopCanvas {
    fn render(&self) -> impl IntoElement {
        let ctx = self.shared.get();
        let mut viewport = ctx.viewport;
        let size = viewport.read().size;
        let (metrics, lines) = grid_for(size.width, size.height, self.icon_px);
        let columns = metrics.columns;
        let device_scale = *Platform::get().current_window().scale_factor.read() as f32;
        let bucket = bucket_px(metrics.icon, device_scale);

        let names: Vec<&str> = (0..self.rows.len())
            .map(|row| self.rows.entry(row).name.as_str())
            .collect();
        let (cells, fresh) = place(&names, &self.arrangement.cells, (columns, lines));
        let lattice = Lattice {
            columns,
            count: self.rows.len(),
            pad_x: MARGIN,
            pad_y: MARGIN,
            item_w: metrics.tile,
            item_h: metrics.tile_height,
            gap_x: metrics.gap,
            gap_y: metrics.gap,
        };
        ctx.lattice.set(Some(lattice));
        *ctx.placed.borrow_mut() = Some(Placed {
            lattice,
            cells: cells.clone(),
            grid: (columns, lines),
        });

        // Files the view put in a cell of its own choosing are told to the host once the folder is whole, so the cell is kept.
        let announce: Vec<(String, Cell)> = if self.rows.listing.complete {
            (0..self.rows.len())
                .filter(|row| fresh[*row])
                .map(|row| {
                    (
                        names[row].to_owned(),
                        (cells[row].0 as u32, cells[row].1 as u32),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let on_place = self.arrangement.on_place.clone();
        use_side_effect_with_deps(&announce, move |announce: &Vec<(String, Cell)>| {
            if !announce.is_empty() {
                on_place.call(announce.clone());
            }
        });

        let pitch = (
            metrics.tile + metrics.gap,
            metrics.tile_height + metrics.gap,
        );
        let tiles: Vec<Element> = (0..self.rows.len())
            .map(|row| {
                let (column, line) = cells[row];
                rect()
                    .key(row)
                    .position(
                        Position::new_absolute()
                            .left(MARGIN + column as f32 * pitch.0)
                            .top(MARGIN + line as f32 * pitch.1),
                    )
                    .child(Tile {
                        shared: self.shared.clone(),
                        rows: self.rows.clone(),
                        row,
                        metrics,
                        icon_px: self.icon_px,
                        bucket,
                    })
                    .into()
            })
            .collect();
        rect()
            .component("DesktopCanvas")
            .expanded()
            .on_sized(move |event: Event<SizedEventData>| {
                viewport.set_if_modified(event.area);
            })
            .children(tiles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(cells: &[(usize, usize)], grid: (usize, usize)) -> Placed {
        Placed {
            lattice: Lattice {
                columns: grid.0,
                count: cells.len(),
                pad_x: 8.0,
                pad_y: 8.0,
                item_w: 100.0,
                item_h: 90.0,
                gap_x: 8.0,
                gap_y: 8.0,
            },
            cells: cells.to_vec(),
            grid,
        }
    }

    fn remembered(list: &[(&str, Cell)]) -> BTreeMap<String, Cell> {
        list.iter()
            .map(|(name, cell)| ((*name).to_owned(), *cell))
            .collect()
    }

    #[test]
    fn files_with_no_cell_fill_the_first_column_down_then_the_next() {
        let (cells, fresh) = place(&["a", "b", "c", "d", "e"], &BTreeMap::new(), (3, 2));
        assert_eq!(cells, vec![(0, 0), (0, 1), (1, 0), (1, 1), (2, 0)]);
        assert!(fresh.iter().all(|fresh| *fresh));
    }

    #[test]
    fn a_remembered_cell_is_kept_and_the_others_go_round_it() {
        let (cells, fresh) = place(&["a", "b", "c"], &remembered(&[("b", (0, 0))]), (3, 3));
        assert_eq!(cells, vec![(0, 1), (0, 0), (0, 2)]);
        assert_eq!(fresh, vec![true, false, true]);
    }

    #[test]
    fn two_files_with_one_remembered_cell_do_not_share_it() {
        let (cells, _) = place(
            &["a", "b"],
            &remembered(&[("a", (1, 1)), ("b", (1, 1))]),
            (3, 3),
        );
        assert_eq!(cells[0], (1, 1));
        assert_ne!(cells[1], (1, 1));
    }

    #[test]
    fn a_remembered_cell_outside_the_screen_shows_the_file_in_a_free_cell() {
        let (cells, fresh) = place(&["a"], &remembered(&[("a", (9, 9))]), (3, 3));
        assert_eq!(cells, vec![(0, 0)]);
        assert_eq!(
            fresh,
            vec![false],
            "it is not forgotten: it was placed once"
        );
    }

    #[test]
    fn more_files_than_cells_stack_in_the_last_cell() {
        let (cells, _) = place(&["a", "b", "c"], &BTreeMap::new(), (1, 2));
        assert_eq!(cells, vec![(0, 0), (0, 1), (0, 1)]);
    }

    #[test]
    fn a_band_covers_the_tiles_it_touches_and_not_the_gaps() {
        let layout = placed(&[(0, 0), (1, 0), (3, 2)], (5, 4));
        // Tile 0 is 8..108 across and 8..98 down; tile 1 starts at 116.
        assert_eq!(
            layout.rows_in(Span::between((100.0, 20.0), (130.0, 40.0))),
            vec![0, 1]
        );
        assert!(
            layout
                .rows_in(Span::between((109.0, 20.0), (115.0, 40.0)))
                .is_empty()
        );
        assert_eq!(
            layout.rows_in(Span::between((0.0, 0.0), (900.0, 900.0))),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn the_row_under_a_point_is_the_tile_that_holds_it() {
        let layout = placed(&[(0, 0), (2, 1)], (5, 4));
        assert_eq!(layout.row_at((20.0, 20.0)), Some(0));
        assert_eq!(
            layout.row_at((8.0 + 2.0 * 108.0 + 5.0, 8.0 + 98.0 + 5.0)),
            Some(1)
        );
        assert_eq!(layout.row_at((112.0, 20.0)), None, "the gap");
    }

    #[test]
    fn an_arrow_goes_to_the_nearest_tile_that_way() {
        // a b .    columns 0..2, lines 0..1
        // c . d
        let layout = placed(&[(0, 0), (1, 0), (0, 1), (2, 1)], (3, 2));
        assert_eq!(layout.step(0, Step::Right), Some(1));
        assert_eq!(layout.step(0, Step::Down), Some(2));
        assert_eq!(
            layout.step(1, Step::Down),
            Some(2),
            "nearest below, though not in line"
        );
        assert_eq!(layout.step(2, Step::Right), Some(3));
        assert_eq!(layout.step(3, Step::Left), Some(2));
        assert_eq!(layout.step(0, Step::Up), None);
        assert_eq!(layout.step(0, Step::Left), None);
    }

    #[test]
    fn a_dragged_tile_goes_to_the_cell_it_was_dropped_on() {
        let layout = placed(&[(0, 0), (1, 0)], (4, 4));
        assert_eq!(layout.moved(&[0], (2, 1)), vec![(0, (2, 1))]);
    }

    #[test]
    fn a_dragged_group_is_held_inside_the_grid_with_its_shape() {
        let layout = placed(&[(0, 0), (1, 0)], (4, 4));
        assert_eq!(
            layout.moved(&[0, 1], (9, 9)),
            vec![(0, (2, 3)), (1, (3, 3))]
        );
        assert_eq!(
            layout.moved(&[0, 1], (-5, -5)),
            vec![(0, (0, 0)), (1, (1, 0))]
        );
    }

    #[test]
    fn a_tile_dropped_on_another_takes_the_nearest_free_cell() {
        let layout = placed(&[(0, 0), (1, 0), (2, 0)], (3, 1));
        // Tile 0 onto tile 1's cell: the only free cell is none but its own old one.
        let moved = layout.moved(&[0], (1, 0));
        assert_eq!(moved, vec![(0, (0, 0))]);
        let layout = placed(&[(0, 0), (1, 1)], (3, 3));
        let moved = layout.moved(&[0], (1, 1));
        assert_ne!(moved[0].1, (1, 1));
        let (column, line) = moved[0].1;
        assert!(column.abs_diff(1) <= 1 && line.abs_diff(1) <= 1);
    }

    #[test]
    fn a_drag_of_pixels_is_a_drag_of_whole_cells() {
        let layout = placed(&[(0, 0)], (4, 4));
        assert_eq!(layout.cells_for((215.0, 10.0)), (2, 0));
        assert_eq!(layout.cells_for((-60.0, 200.0)), (-1, 2));
        assert_eq!(layout.cells_for((20.0, 20.0)), (0, 0));
    }
}
