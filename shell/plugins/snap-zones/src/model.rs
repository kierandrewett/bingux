//! What snap assist decides from a drag: which regions exist, which one the pointer is on, whether the picker is open, and what a
//! drop does (`SnapAssist.qml`). It holds no window and draws nothing: the pointer and the geometry go in, the answers come out.

use crate::layouts::{Gaps, Layout, Place, Rect, Region, edge_regions, target};

/// The room the top bar takes (`Theme.barHeight`): the picker stands below it.
pub const BAR_HEIGHT: f64 = 32.0;
/// How far the window must have been moved before snap assist shows anything, in pixels.
const MOVED: f64 = 8.0;
/// The width and height of the small bar that opens the picker.
pub const PILL_TRIGGER: (f64, f64) = (112.0, 36.0);
/// The size of a layout's miniature and the distance between two (`SnapAssist.qml`'s `104`, `60`, `116` and `80`).
pub const MINI: (f64, f64) = (104.0, 60.0);
pub const STEP: (f64, f64) = (116.0, 80.0);
/// The room round the miniatures inside the card.
pub const PAD: f64 = 12.0;

/// A drag that is going on.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    /// Where the pointer was when the assist took the drag.
    pub origin: (f64, f64),
    pub pointer: (f64, f64),
    /// The monitor the pointer is over, and the work area of it.
    pub monitor: Rect,
    pub area: Rect,
    /// Whether the picker is open: the pointer went to the small bar, or stayed over the picker.
    pub expanded: bool,
    /// Control is held: the tiles of the active layout cover the whole work area.
    pub control: bool,
}

/// How snap assist stands.
#[derive(Clone, Debug)]
pub struct Model {
    layouts: Vec<Layout>,
    gaps: Gaps,
    /// The layout the last drop or choice used (`activeLayout`).
    active: usize,
    drag: Option<Drag>,
    /// Keyboard mode: the monitor and work area it opened on, and the region the arrow keys are on.
    keyboard: Option<Keyboard>,
}

/// The picker opened with the keyboard for a window.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyboard {
    pub monitor: Rect,
    pub area: Rect,
    pub selection: usize,
}

/// What a drop or a choice does.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub place: Place,
    /// The layout it belongs to, which becomes the active one.
    pub layout: Option<usize>,
    pub area: Rect,
    pub gaps: Gaps,
}

impl Model {
    pub fn new(layouts: Vec<Layout>, gaps: Gaps, active: usize) -> Self {
        let active = active.min(layouts.len().saturating_sub(1));
        Self {
            layouts,
            gaps,
            active,
            drag: None,
            keyboard: None,
        }
    }

    pub fn layouts(&self) -> &[Layout] {
        &self.layouts
    }

    pub fn gaps(&self) -> Gaps {
        self.gaps
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn set_active(&mut self, layout: usize) {
        self.active = layout.min(self.layouts.len().saturating_sub(1));
    }

    pub fn drag(&self) -> Option<&Drag> {
        self.drag.as_ref()
    }

    pub fn keyboard(&self) -> Option<&Keyboard> {
        self.keyboard.as_ref()
    }

    // ---- the picker's geometry ----------------------------------------------------------------------------------------------

    /// The miniatures in a row: as many as fit the work area less 48 pixels, at most the layouts there are.
    pub fn columns(&self, area: &Rect) -> usize {
        let fit = ((area.width - 48.0) / STEP.0).floor().max(1.0) as usize;
        fit.min(self.layouts.len()).max(1)
    }

    pub fn rows(&self, area: &Rect) -> usize {
        self.layouts.len().div_ceil(self.columns(area))
    }

    /// The card's size.
    pub fn picker_size(&self, area: &Rect) -> (f64, f64) {
        let columns = self.columns(area) as f64;
        let rows = self.rows(area) as f64;
        (
            (columns - 1.0) * STEP.0 + MINI.0 + 2.0 * PAD,
            rows * STEP.1 + 4.0,
        )
    }

    /// The card's top left corner: centred on the work area, below the bar.
    pub fn picker_origin(&self, monitor: &Rect, area: &Rect) -> (f64, f64) {
        let (width, _) = self.picker_size(area);
        let y = (monitor.y + BAR_HEIGHT + 8.0).max(area.y + 8.0);
        (area.x + area.width / 2.0 - width / 2.0, y)
    }

    /// The small bar's trigger rectangle.
    fn trigger(&self, monitor: &Rect, area: &Rect) -> Rect {
        let (_, y) = self.picker_origin(monitor, area);
        let centre = area.x + area.width / 2.0;
        Rect::new(
            centre - PILL_TRIGGER.0 / 2.0,
            y - PILL_TRIGGER.1 / 2.0,
            PILL_TRIGGER.0,
            PILL_TRIGGER.1,
        )
    }

    /// Where the pointer keeps the picker open: the card and 48 pixels round it, up to the top of the monitor.
    fn reach(&self, monitor: &Rect, area: &Rect) -> Rect {
        let (x, y) = self.picker_origin(monitor, area);
        let (width, height) = self.picker_size(area);
        Rect::new(
            x - 48.0,
            monitor.y,
            width + 96.0,
            y - monitor.y + height + 48.0,
        )
    }

    // ---- a drag --------------------------------------------------------------------------------------------------------------

    /// A move began or the pointer moved. A pointer on another monitor starts the drag over: the picker closes and the distance moved
    /// counts from there.
    pub fn drag_to(&mut self, pointer: (f64, f64), monitor: Rect, area: Rect, control: bool) {
        let fresh = self
            .drag
            .as_ref()
            .is_none_or(|drag| drag.monitor != monitor);
        let (origin, expanded) = match (&self.drag, fresh) {
            (Some(drag), false) => (drag.origin, drag.expanded),
            _ => (pointer, false),
        };
        let mut drag = Drag {
            origin,
            pointer,
            monitor,
            area,
            expanded,
            control,
        };
        self.keyboard = None;
        if !self.moved(&drag) {
            drag.expanded = false;
        } else {
            let reach = if drag.expanded {
                self.reach(&monitor, &area)
            } else {
                self.trigger(&monitor, &area)
            };
            drag.expanded = reach.contains(pointer.0, pointer.1);
        }
        self.drag = Some(drag);
    }

    fn moved(&self, drag: &Drag) -> bool {
        (drag.pointer.0 - drag.origin.0).hypot(drag.pointer.1 - drag.origin.1) >= MOVED
    }

    /// Whether the window has moved far enough for snap assist to show.
    pub fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| self.moved(drag))
    }

    /// The drag ended or was cancelled.
    pub fn end_drag(&mut self) -> Option<Drag> {
        self.drag.take()
    }

    // ---- the keyboard picker -------------------------------------------------------------------------------------------------

    pub fn open_keyboard(&mut self, monitor: Rect, area: Rect) {
        self.drag = None;
        self.keyboard = Some(Keyboard {
            monitor,
            area,
            selection: 0,
        });
    }

    pub fn close_keyboard(&mut self) {
        self.keyboard = None;
    }

    /// The arrow keys, Tab and Shift+Tab: the next region (`step` 1) or the one before.
    pub fn step_selection(&mut self, step: isize) {
        let count = self.regions().len();
        if let (Some(keyboard), true) = (self.keyboard.as_mut(), count > 0) {
            let at = keyboard.selection as isize + step;
            keyboard.selection = at.rem_euclid(count as isize) as usize;
        }
    }

    /// The pointer is on a miniature's tile (keyboard mode): it becomes the selection.
    pub fn select(&mut self, id: &str) {
        let at = self.regions().iter().position(|region| region.id == id);
        if let (Some(keyboard), Some(at)) = (self.keyboard.as_mut(), at) {
            keyboard.selection = at;
        }
    }

    // ---- regions and the one the pointer is on -------------------------------------------------------------------------------

    /// Whether the picker's miniatures are regions: it is open, or Control or the keyboard asks for the layout.
    fn layout_regions_wanted(&self) -> bool {
        match (&self.drag, &self.keyboard) {
            (_, Some(_)) => true,
            (Some(drag), None) => drag.expanded || drag.control,
            _ => false,
        }
    }

    /// Every place a drop can tile the window now (`regions` of `SnapAssist.qml`): the edges of the monitor, and the tiles of the
    /// layouts, in the card or, with Control, over the whole work area for the active layout.
    pub fn regions(&self) -> Vec<Region> {
        let (monitor, area, control, keyboard) = match (&self.drag, &self.keyboard) {
            (Some(drag), None) => {
                if !self.moved(drag) {
                    return Vec::new();
                }
                (drag.monitor, drag.area, drag.control, false)
            }
            (_, Some(keyboard)) => (keyboard.monitor, keyboard.area, false, true),
            _ => return Vec::new(),
        };
        let mut list = if self.drag.is_some() && !control && !keyboard {
            edge_regions(&monitor, &area, self.gaps)
        } else {
            Vec::new()
        };
        if !self.layout_regions_wanted() {
            return list;
        }
        let (px, py) = self.picker_origin(&monitor, &area);
        let columns = self.columns(&area);
        let active = self.active.min(self.layouts.len().saturating_sub(1));
        for (li, layout) in self.layouts.iter().enumerate() {
            if control && li != active {
                continue;
            }
            for (ti, tile) in layout.tiles.iter().enumerate() {
                let hit = if control {
                    Rect::new(
                        area.x + tile.x * area.width,
                        area.y + tile.y * area.height,
                        tile.width * area.width,
                        tile.height * area.height,
                    )
                } else {
                    Rect::new(
                        px + PAD + (li % columns) as f64 * STEP.0 + tile.x * MINI.0,
                        py + PAD + (li / columns) as f64 * STEP.1 + tile.y * MINI.1,
                        tile.width * MINI.0,
                        tile.height * MINI.1,
                    )
                };
                list.push(Region {
                    id: format!("{li}:{ti}"),
                    layout: Some(li),
                    hit,
                    place: Place::Tile(*tile),
                    target: target(tile, &area, self.gaps),
                });
            }
        }
        list
    }

    /// The region the pointer is on, or the keyboard's selection.
    pub fn selected(&self) -> Option<Region> {
        let regions = self.regions();
        if let Some(keyboard) = &self.keyboard {
            return regions.get(keyboard.selection).cloned();
        }
        let drag = self.drag.as_ref()?;
        regions
            .into_iter()
            .find(|region| region.hit.contains(drag.pointer.0, drag.pointer.1))
    }

    /// What dropping the window here does.
    pub fn choice(&self) -> Option<Choice> {
        let region = self.selected()?;
        let area = self
            .drag
            .as_ref()
            .map(|drag| drag.area)
            .or(self.keyboard.as_ref().map(|keyboard| keyboard.area))?;
        Some(Choice {
            place: region.place,
            layout: region.layout,
            area,
            gaps: self.gaps,
        })
    }

    // ---- what is shown ------------------------------------------------------------------------------------------------------

    /// Whether the card is up at all: in keyboard mode, and during a drag without Control.
    pub fn card_up(&self) -> bool {
        self.keyboard.is_some()
            || self
                .drag
                .as_ref()
                .is_some_and(|drag| !drag.control && self.moved(drag))
    }

    /// Whether the card is opened out; otherwise only its small bar shows.
    pub fn picker_open(&self) -> bool {
        self.keyboard.is_some()
            || self
                .drag
                .as_ref()
                .is_some_and(|drag| drag.expanded && !drag.control && self.moved(drag))
    }

    /// How strong the corner marks are: 0 off a drag, 0.65 while the pointer is on no region, 0.25 on one.
    pub fn guide_opacity(&self) -> f64 {
        match &self.drag {
            Some(drag) if !drag.control && self.moved(drag) => {
                if self.selected().is_some() {
                    0.25
                } else {
                    0.65
                }
            }
            _ => 0.0,
        }
    }

    /// The outlines of the tiles that Control shows over the work area.
    pub fn outlines(&self) -> Vec<Rect> {
        match &self.drag {
            Some(drag) if drag.control && self.moved(drag) => {
                self.regions().iter().map(|region| region.target).collect()
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouts::defaults;

    const MONITOR: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    const AREA: Rect = Rect::new(0.0, 32.0, 1920.0, 1048.0);
    const GAPS: Gaps = Gaps {
        inner: 8.0,
        outer: 8.0,
    };

    fn model() -> Model {
        Model::new(defaults(), GAPS, 0)
    }

    fn drag(model: &mut Model, from: (f64, f64), to: (f64, f64), control: bool) {
        model.drag_to(from, MONITOR, AREA, control);
        model.drag_to(to, MONITOR, AREA, control);
    }

    #[test]
    fn the_card_is_as_wide_as_the_miniatures_in_a_row_and_stands_below_the_bar_in_the_middle() {
        let model = model();
        assert_eq!(model.columns(&AREA), 5);
        assert_eq!(model.rows(&AREA), 1);
        assert_eq!(model.picker_size(&AREA), (4.0 * 116.0 + 104.0 + 24.0, 84.0));
        let (x, y) = model.picker_origin(&MONITOR, &AREA);
        assert_eq!(y, 40.0);
        assert_eq!(x, 960.0 - 296.0);
        let narrow = Rect::new(0.0, 32.0, 400.0, 600.0);
        assert_eq!(model.columns(&narrow), 3);
        assert_eq!(model.rows(&narrow), 2);
        assert_eq!(model.picker_size(&narrow).1, 164.0);
    }

    #[test]
    fn nothing_shows_until_the_window_has_moved_eight_pixels() {
        let mut model = model();
        model.drag_to((500.0, 500.0), MONITOR, AREA, false);
        model.drag_to((504.0, 503.0), MONITOR, AREA, false);
        assert!(!model.dragging() && model.regions().is_empty() && !model.card_up());
        assert_eq!(model.guide_opacity(), 0.0);
        model.drag_to((508.0, 503.0), MONITOR, AREA, false);
        assert!(model.dragging() && model.card_up());
        assert_eq!(model.guide_opacity(), 0.65);
    }

    #[test]
    fn the_pointer_on_an_edge_selects_it_and_dims_the_marks() {
        let mut model = model();
        drag(&mut model, (500.0, 500.0), (2.0, 540.0), false);
        let chosen = model.selected().unwrap();
        assert_eq!(chosen.id, "edge:left");
        assert_eq!(model.guide_opacity(), 0.25);
        assert!(!model.picker_open(), "an edge does not open the picker");
        drag(&mut model, (500.0, 500.0), (960.0, 2.0), false);
        assert_eq!(model.choice().unwrap().place, Place::Maximise);
    }

    #[test]
    fn the_pointer_at_the_small_bar_opens_the_card_and_it_stays_open_round_the_card() {
        let mut model = model();
        drag(&mut model, (500.0, 500.0), (960.0, 40.0), false);
        assert!(model.picker_open());
        // 40 pixels left of the card is still inside its reach; beyond 48 it closes.
        model.drag_to((960.0 - 296.0 - 40.0, 120.0), MONITOR, AREA, false);
        assert!(model.picker_open());
        model.drag_to((960.0 - 296.0 - 60.0, 120.0), MONITOR, AREA, false);
        assert!(!model.picker_open());
        // Away from the bar and not open, the pointer on the card's place opens nothing.
        let mut other = self::model();
        drag(&mut other, (500.0, 500.0), (960.0, 300.0), false);
        assert!(!other.picker_open());
    }

    #[test]
    fn an_open_card_selects_the_tile_under_the_pointer_and_a_choice_names_its_layout() {
        let mut model = model();
        drag(&mut model, (500.0, 500.0), (960.0, 40.0), false);
        let (x, y) = model.picker_origin(&MONITOR, &AREA);
        // The right half of the first layout ("Halves"): 12 px in, 104 wide, the second tile starts at 52.
        model.drag_to((x + 12.0 + 60.0, y + 12.0 + 20.0), MONITOR, AREA, false);
        let chosen = model.selected().unwrap();
        assert_eq!(chosen.id, "0:1");
        let choice = model.choice().unwrap();
        assert_eq!(choice.layout, Some(0));
        assert_eq!(chosen.target, Rect::new(964.0, 40.0, 948.0, 1032.0));
    }

    #[test]
    fn control_lays_the_active_layout_over_the_work_area_and_hides_the_card() {
        let mut model = Model::new(defaults(), GAPS, 3);
        drag(&mut model, (500.0, 500.0), (1500.0, 800.0), true);
        assert!(!model.card_up());
        assert_eq!(model.guide_opacity(), 0.0);
        assert_eq!(model.outlines().len(), 4, "the quarters");
        let chosen = model.selected().unwrap();
        assert_eq!(chosen.id, "3:3", "the bottom right quarter");
        assert_eq!(model.choice().unwrap().layout, Some(3));
    }

    #[test]
    fn a_pointer_on_another_monitor_starts_the_drag_over() {
        let mut model = model();
        drag(&mut model, (500.0, 500.0), (960.0, 40.0), false);
        assert!(model.picker_open());
        let other = Rect::new(1920.0, 0.0, 1920.0, 1080.0);
        let other_area = Rect::new(1920.0, 0.0, 1920.0, 1080.0);
        model.drag_to((2900.0, 40.0), other, other_area, false);
        assert!(
            !model.dragging(),
            "the distance counts from the new monitor"
        );
        assert!(!model.picker_open());
    }

    #[test]
    fn the_keyboard_walks_the_tiles_round_and_a_choice_is_the_selected_one() {
        let mut model = model();
        model.open_keyboard(MONITOR, AREA);
        assert!(model.card_up() && model.picker_open());
        assert_eq!(model.regions().len(), 2 + 2 + 3 + 4 + 3);
        assert_eq!(model.selected().unwrap().id, "0:0");
        model.step_selection(-1);
        assert_eq!(
            model.selected().unwrap().id,
            "4:2",
            "backwards from the first wraps to the last"
        );
        model.step_selection(1);
        model.step_selection(1);
        assert_eq!(model.selected().unwrap().id, "0:1");
        model.select("3:2");
        assert_eq!(model.choice().unwrap().layout, Some(3));
        model.close_keyboard();
        assert!(model.selected().is_none());
    }

    #[test]
    fn the_active_layout_is_kept_inside_the_layouts() {
        let mut model = Model::new(defaults(), GAPS, 40);
        assert_eq!(model.active(), 4);
        model.set_active(99);
        assert_eq!(model.active(), 4);
    }
}
