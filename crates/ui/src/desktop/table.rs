//! The desktop table (`DataTable.qml`, `TableRowSurface.qml`, and the way `ProcessTable.qml` uses them): a heading row of
//! sort buttons over rows that are selected by pointer or keyboard.
//!
//! - The heading row is 34 px high on the elevated fill with 6 px corners. A heading is a button whose hover fill is the hover
//!   paint (rounded at the table's two ends only); its words are the caller's, so a sort arrow or a note about a group is part
//!   of them; the sorted column's heading is semibold and in the text ink, the others muted.
//! - A row is `row_height` high with 6 px corners. Its fill is the selection paint when selected, the hover paint under the
//!   pointer, and it has a 1 px accent ring while it holds the keyboard cursor. What a row shows in each column is the caller's.
//! - A press selects (Ctrl toggles, Shift extends from the anchor), dragging over rows with the button down extends the
//!   selection, a right press or the Menu key or Shift+F10 asks for the menu of the selection. Up, Down, Home and End move the
//!   cursor and select (Shift extends), Ctrl+A selects every row and Escape clears the selection.
//! - The first column takes what the fixed ones leave, never less than its minimum.

use std::rc::Rc;

use freya::prelude::*;

use super::tooltip::AnchorRect;
use crate::component::ComponentName;
use crate::controls::press::point_of;
use crate::selection::{Gesture, Selection, SelectionMode};
use crate::shell::panel::{PanelRect, PanelTrigger};
use crate::shell::{MenuItem, Overlays};
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;
use crate::typography::TextStyle;
use crate::wheel::{WheelStep, WheelSteps};

/// How tall the heading row is (`DataTable.qml`: `height: 34`).
pub const HEADING_HEIGHT: f32 = 34.0;

/// Rows a wheel notch moves (`DataTable.qml:48-71`: `angleDelta.y / 30` rows of a 120 notch).
pub const ROWS_PER_NOTCH: f64 = 4.0;
/// A column step of Shift and the wheel, in px (`DataTable.qml:60-61`: `contentX - xSteps * 34`).
pub const COLUMN_STEP: f64 = 34.0;
/// What a notch of a mouse's separate horizontal wheel moves a wide table, in px (`HorizontalWheelScroll.qml:12`:
/// `angleDelta.x / 120 * 136`), the same distance as four column steps.
pub const SIDEWAYS_NOTCH: f64 = 136.0;

/// `HorizontalWheelScroll.qml`: the rule of every view that scrolls sideways with a mouse's separate horizontal wheel (a
/// wide table, a database preview, the pages of a search preview): 136 px a notch, a touchpad's delta as it is.
pub fn sideways_wheel_steps() -> WheelSteps {
    WheelSteps {
        horizontal: WheelStep::pixels(SIDEWAYS_NOTCH),
        ..WheelSteps::default()
    }
}
/// The corner radius of the heading row, a heading's two ends and a row's fill.
const CORNER: f32 = 6.0;

/// The width of a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeskColumn {
    /// The fixed width, or `None` for the column that takes what is left.
    pub width: Option<f32>,
    /// The least a flexible column has.
    pub min: f32,
    /// Heading and cells are aligned to the end.
    pub align_end: bool,
}

impl DeskColumn {
    /// A column of `width` logical pixels.
    pub const fn fixed(width: f32) -> Self {
        Self {
            width: Some(width),
            min: width,
            align_end: false,
        }
    }

    /// The column that takes the room the fixed ones leave, and never less than `min`.
    pub const fn flex(min: f32) -> Self {
        Self {
            width: None,
            min,
            align_end: false,
        }
    }

    /// Aligns the heading and the cells to the end (numbers).
    pub const fn align_end(mut self) -> Self {
        self.align_end = true;
        self
    }
}

/// What a heading says.
#[derive(Clone, Debug, PartialEq)]
pub struct DeskHeading {
    pub label: String,
    /// This column is the sort: its heading is semibold and in the text ink.
    pub sorted: bool,
}

type MenuFn = Rc<dyn Fn(&[String]) -> Vec<MenuItem>>;
/// The pointer reached a row (its key and where the row is, in the surface's coordinates) or left it (`None`).
type RowHover = EventHandler<Option<(String, AnchorRect)>>;
type CellsFn<T> = Rc<dyn Fn(&T, &Tokens) -> Vec<Element>>;

/// A table of `rows`, one `cells` element per column. See the module's page for what it does.
pub fn desk_table<T: 'static>(
    rows: Rc<Vec<T>>,
    columns: Vec<DeskColumn>,
    key: impl Fn(&T) -> String + 'static,
    cells: impl Fn(&T, &Tokens) -> Vec<Element> + 'static,
) -> DeskTable<T> {
    DeskTable {
        rows,
        columns: Rc::new(columns),
        row_height: 34.0,
        key: Rc::new(key),
        cells: Rc::new(cells),
        headings: Rc::new(Vec::new()),
        selection: None,
        menu: None,
        on_sort: EventHandler::new(|_: usize| {}),
        on_row_hover: None,
        label: String::new(),
    }
}

/// See [`desk_table`].
pub struct DeskTable<T> {
    rows: Rc<Vec<T>>,
    columns: Rc<Vec<DeskColumn>>,
    row_height: f32,
    key: Rc<dyn Fn(&T) -> String>,
    cells: CellsFn<T>,
    headings: Rc<Vec<DeskHeading>>,
    selection: Option<State<Selection<String>>>,
    menu: Option<MenuFn>,
    on_sort: EventHandler<usize>,
    on_row_hover: Option<RowHover>,
    label: String,
}

impl<T> PartialEq for DeskTable<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.rows, &other.rows)
            && Rc::ptr_eq(&self.columns, &other.columns)
            && self.row_height == other.row_height
            && Rc::ptr_eq(&self.key, &other.key)
            && Rc::ptr_eq(&self.cells, &other.cells)
            && self.headings == other.headings
            && self.selection == other.selection
            && self.menu.as_ref().map(Rc::as_ptr) == other.menu.as_ref().map(Rc::as_ptr)
            && self.on_sort == other.on_sort
            && self.on_row_hover == other.on_row_hover
            && self.label == other.label
    }
}

impl<T: 'static> DeskTable<T> {
    /// How tall a row is.
    pub fn row_height(mut self, height: f32) -> Self {
        self.row_height = height;
        self
    }

    /// The words of the headings, one per column.
    pub fn headings(mut self, headings: Vec<DeskHeading>) -> Self {
        self.headings = Rc::new(headings);
        self
    }

    /// Told which column's heading was pressed.
    pub fn on_sort(mut self, handler: impl Into<EventHandler<usize>>) -> Self {
        self.on_sort = handler.into();
        self
    }

    /// The selection, owned by the caller so it can read it and clear it.
    pub fn selection(mut self, selection: State<Selection<String>>) -> Self {
        self.selection = Some(selection);
        self
    }

    /// The menu of the selection, given the keys of the selected rows in the order shown.
    pub fn row_menu(mut self, menu: impl Fn(&[String]) -> Vec<MenuItem> + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// Told which row the pointer is on and where that row is, in the coordinates of the surface the table is drawn on, and
    /// `None` when it leaves: what a host needs to hang a tooltip on a row.
    pub fn on_row_hover(
        mut self,
        handler: impl Into<EventHandler<Option<(String, AnchorRect)>>>,
    ) -> Self {
        self.on_row_hover = Some(handler.into());
        self
    }

    /// The table's name for assistive technology.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

/// The widths of the columns in a table `width` wide.
pub fn column_widths(columns: &[DeskColumn], width: f32) -> Vec<f32> {
    let fixed: f32 = columns.iter().filter_map(|column| column.width).sum();
    columns
        .iter()
        .map(|column| {
            column
                .width
                .unwrap_or_else(|| (width - fixed).max(column.min))
        })
        .collect()
}

/// Where the keyboard cursor goes for `key` from `at` among `count` rows, a page being `page` rows.
pub fn table_step(at: Option<usize>, count: usize, key: &NamedKey, page: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let last = count - 1;
    let at = at.unwrap_or(0).min(last);
    match key {
        NamedKey::ArrowDown => Some((at + 1).min(last)),
        NamedKey::ArrowUp => Some(at.saturating_sub(1)),
        NamedKey::Home => Some(0),
        NamedKey::End => Some(last),
        NamedKey::PageDown => Some((at + page).min(last)),
        NamedKey::PageUp => Some(at.saturating_sub(page)),
        _ => None,
    }
}

/// What a row and the table share: the state a press changes.
struct Shared<T> {
    rows: Rc<Vec<T>>,
    key: Rc<dyn Fn(&T) -> String>,
    selection: State<Selection<String>>,
    cursor: State<Option<usize>>,
    dragging: State<bool>,
    menu: Option<MenuFn>,
    hover: Option<RowHover>,
    overlays: Option<Overlays>,
    owner: AccessibilityId,
}

impl<T: 'static> Shared<T> {
    fn key_at(&self, index: usize) -> Option<String> {
        self.rows.get(index).map(|row| (self.key)(row))
    }

    fn select(&self, index: usize, gesture: Gesture) {
        let mut selection = self.selection;
        let mut next = selection.peek().clone();
        let anchor = next.anchor().and_then(|anchor| {
            (0..self.rows.len()).find(|&i| self.key_at(i).as_ref() == Some(anchor))
        });
        if next.apply(
            SelectionMode::Multiple,
            gesture,
            index,
            |i| self.key_at(i),
            anchor,
        ) {
            selection.set(next);
        }
        let mut cursor = self.cursor;
        cursor.set_if_modified(Some(index));
    }

    fn open_menu(&self, index: usize, trigger: PanelTrigger, keyboard: bool) {
        let (Some(menu), Some(overlays)) = (&self.menu, self.overlays) else {
            return;
        };
        if let Some(key) = self.key_at(index)
            && !self.selection.peek().contains(&key)
        {
            self.select(index, Gesture::Replace);
        }
        let held = self.selection.peek().clone();
        let keys: Vec<String> = (0..self.rows.len())
            .filter_map(|i| self.key_at(i))
            .filter(|key| held.contains(key))
            .collect();
        if keys.is_empty() {
            return;
        }
        let items = menu(&keys);
        if !items.is_empty() {
            overlays.show_menu_from(Some(self.owner), trigger, items, keyboard);
        }
    }
}

impl<T: 'static> Component for DeskTable<T> {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let scroll = use_scroll_controller(ScrollConfig::default);
        let mut outer = use_state(Area::default);
        let mut viewport = use_state(Area::default);
        let own = use_state(Selection::<String>::new);
        let selection = self.selection.unwrap_or(own);
        let cursor = use_state(|| None::<usize>);
        let dragging = use_state(|| false);
        let overlays = use_try_consume::<Overlays>();
        let shared = Shared {
            rows: self.rows.clone(),
            key: self.key.clone(),
            selection,
            cursor,
            dragging,
            menu: self.menu.clone(),
            hover: self.on_row_hover.clone(),
            overlays,
            owner: a11y_id,
        };
        let count = self.rows.len();
        let width = outer.read().width();
        let widths = Rc::new(column_widths(&self.columns, width));
        let height = self.row_height;
        let held = selection.read().clone();

        let headings = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    w_full(),
                    rounded(Radius::Table),
                    bg(Paint::Desk(DeskPaint::Elevated)),
                ],
            )
            .height(Size::px(HEADING_HEIGHT))
            .children(self.columns.iter().enumerate().map(|(at, column)| {
                let heading = self.headings.get(at).cloned().unwrap_or(DeskHeading {
                    label: String::new(),
                    sorted: false,
                });
                Element::from(Heading {
                    heading,
                    width: widths[at],
                    align_end: column.align_end,
                    first: at == 0,
                    last: at + 1 == self.columns.len(),
                    index: at,
                    on_sort: self.on_sort.clone(),
                })
            }));

        let data = RowsData {
            shared: shared.clone(),
            columns: self.columns.clone(),
            widths: widths.clone(),
            cells: self.cells.clone(),
            selection: held.clone(),
            cursor: cursor.read().filter(|_| focus() != Focus::Not),
            height,
        };
        let body = VirtualScrollView::new_with_data_controlled(
            data,
            |item, data: &RowsData<T>| {
                let Some(row) = data.shared.rows.get(item.index) else {
                    return rect().key(item.index).into();
                };
                let key = (data.shared.key)(row);
                Element::from(Row {
                    selected: data.selection.contains(&key),
                    focused: data.cursor == Some(item.index),
                    index: item.index,
                    shared: data.shared.clone(),
                    columns: data.columns.clone(),
                    widths: data.widths.clone(),
                    cells: data.cells.clone(),
                    row: item.index,
                    height: data.height,
                    version: Rc::as_ptr(&data.shared.rows) as usize,
                })
            },
            scroll,
        )
        .length(count)
        .item_size(height)
        .scroll_with_arrows(false)
        // Four rows a notch, in whole rows (the rest of a high-resolution turn is kept); a touchpad moves a row for each
        // row height of its delta (`DataTable.qml:48-71`).
        .wheel_steps(WheelSteps {
            vertical: WheelStep::rows(ROWS_PER_NOTCH, f64::from(height)),
            ..WheelSteps::default()
        })
        .initial_size(viewport.peek().size)
        .on_sized(move |event: Event<SizedEventData>| viewport.set_if_modified(event.area));

        // Columns that do not fit make the table as wide as they are and scroll it sideways (`DataTable.qml`: a Flickable with
        // `contentWidth: tableWidth`); the heading row and the rows move together.
        let total: f32 = widths.iter().sum();
        let sideways = width > 0.0 && total > width + 0.5;
        let table = rect()
            .tw(&tokens, &[flex_col(), h_full(), gap(S2)])
            .width(if sideways {
                Size::px(total)
            } else {
                Size::fill()
            })
            .child(headings)
            .child(rect().tw(&tokens, &[w_full(), h_flex()]).child(body));
        let content: Element = if sideways {
            ScrollView::new()
                // ui-lint: allow(the scroll view's own axis, not a box style)
                .direction(Direction::Horizontal)
                .scroll_with_arrows(false)
                // A mouse's own horizontal wheel moves 136 px a notch and a touchpad as far as it goes
                // (`HorizontalWheelScroll.qml`); Shift and the vertical wheel moves whole 34 px columns, four a notch
                // (`DataTable.qml`).
                .wheel_steps(WheelSteps {
                    swapped: Some(WheelStep::rows(ROWS_PER_NOTCH, COLUMN_STEP)),
                    ..sideways_wheel_steps()
                })
                .child(table)
                .into_element()
        } else {
            table.into_element()
        };

        let label = self.label.clone();
        let keys = shared.clone();
        rect()
            .component("DeskTable")
            .a11y_id(a11y_id)
            .a11y_focusable(true)
            .a11y_enabled(true)
            .a11y_role(AccessibilityRole::Grid)
            .a11y_alt(label)
            .tw(&tokens, &[flex_col(), w_full(), h_full(), gap(S2)])
            .on_sized(move |event: Event<SizedEventData>| outer.set_if_modified(event.area))
            .on_global_pointer_up(move |_| {
                let mut dragging = dragging;
                dragging.set_if_modified(false);
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if key_down(&keys, &event, viewport.peek().height(), height, scroll) {
                    event.stop_propagation();
                    event.prevent_default();
                }
            })
            .child(content)
    }
}

/// A key went down while the table holds the keyboard. Returns whether it was used.
fn key_down<T: 'static>(
    shared: &Shared<T>,
    event: &Event<KeyboardEventData>,
    view: f32,
    row_height: f32,
    mut scroll: ScrollController,
) -> bool {
    let count = shared.rows.len();
    let held = event.modifiers;
    let ctrl = held.contains(Modifiers::CONTROL) || held.contains(Modifiers::META);
    let shift = held.contains(Modifiers::SHIFT);
    let at = *shared.cursor.peek();
    match &event.key {
        Key::Character(text) if ctrl && text.eq_ignore_ascii_case("a") => {
            let mut selection = shared.selection;
            let mut next = selection.peek().clone();
            next.select_all((0..count).filter_map(|i| shared.key_at(i)));
            selection.set(next);
            true
        }
        Key::Named(NamedKey::Escape) => {
            let mut selection = shared.selection;
            selection.write().clear();
            true
        }
        Key::Named(NamedKey::ContextMenu) => {
            let Some(row) = at else {
                return false;
            };
            shared.open_menu(row, keyboard_trigger(shared, row, row_height), true);
            true
        }
        Key::Named(NamedKey::F10) if shift => {
            let Some(row) = at else {
                return false;
            };
            shared.open_menu(row, keyboard_trigger(shared, row, row_height), true);
            true
        }
        Key::Named(named) => {
            let page = ((view / row_height) as usize).max(1);
            let Some(to) = table_step(at, count, named, page) else {
                return false;
            };
            // The first press of an arrow with no cursor lands on the cursor's start, not one past it.
            let to = if at.is_none() && matches!(named, NamedKey::ArrowDown | NamedKey::ArrowUp) {
                0
            } else {
                to
            };
            let current = <(i32, i32)>::from(scroll).1;
            let top = (-(current) as f32 / row_height).max(0.0);
            let bottom = top + (view / row_height).floor() - 1.0;
            let wanted = to as f32;
            if wanted < top {
                scroll.scroll_to_y(-((to as f32) * row_height) as i32);
            } else if wanted > bottom {
                scroll.scroll_to_y(
                    -(((to as f32) - (view / row_height).floor() + 1.0) * row_height) as i32,
                );
            }
            shared.select(
                to,
                if shift {
                    Gesture::Extend
                } else {
                    Gesture::Replace
                },
            );
            true
        }
        _ => false,
    }
}

fn keyboard_trigger<T: 'static>(shared: &Shared<T>, row: usize, row_height: f32) -> PanelTrigger {
    let _ = shared;
    let area = Area::new(
        (24.0, row as f32 * row_height).into(),
        (240.0, row_height).into(),
    );
    PanelTrigger::Keyboard(PanelRect::from_area(&area))
}

/// Everything the visible rows are given.
struct RowsData<T> {
    shared: Shared<T>,
    columns: Rc<Vec<DeskColumn>>,
    widths: Rc<Vec<f32>>,
    cells: CellsFn<T>,
    selection: Selection<String>,
    cursor: Option<usize>,
    height: f32,
}

impl<T> Clone for RowsData<T> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            columns: self.columns.clone(),
            widths: self.widths.clone(),
            cells: self.cells.clone(),
            selection: self.selection.clone(),
            cursor: self.cursor,
            height: self.height,
        }
    }
}

impl<T> PartialEq for RowsData<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.shared.rows, &other.shared.rows)
            && Rc::ptr_eq(&self.columns, &other.columns)
            && Rc::ptr_eq(&self.widths, &other.widths)
            && Rc::ptr_eq(&self.cells, &other.cells)
            && self.selection == other.selection
            && self.cursor == other.cursor
            && self.height == other.height
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self {
            rows: self.rows.clone(),
            key: self.key.clone(),
            selection: self.selection,
            cursor: self.cursor,
            dragging: self.dragging,
            menu: self.menu.clone(),
            hover: self.hover.clone(),
            overlays: self.overlays,
            owner: self.owner,
        }
    }
}

/// One heading: a button.
struct Heading {
    heading: DeskHeading,
    width: f32,
    align_end: bool,
    first: bool,
    last: bool,
    index: usize,
    on_sort: EventHandler<usize>,
}

impl PartialEq for Heading {
    fn eq(&self, other: &Self) -> bool {
        self.heading == other.heading
            && self.width == other.width
            && self.align_end == other.align_end
            && self.first == other.first
            && self.last == other.last
            && self.index == other.index
            && self.on_sort == other.on_sort
    }
}

impl Component for Heading {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let sorted = self.heading.sorted;
        let style = if sorted {
            crate::style::DESK_TEXT_STRONG
        } else {
            crate::style::DESK_TEXT
        }
        .in_ink(crate::typography::Ink::Desk(if sorted {
            DeskPaint::Text
        } else {
            DeskPaint::Muted
        }));
        let (first, last) = (self.first, self.last);
        let (left, right) = (
            if first { CORNER } else { 0.0 },
            if last { CORNER } else { 0.0 },
        );
        let radius = CornerRadius::new(left, right, right, left);
        let on_sort = self.on_sort.clone();
        let index = self.index;
        rect()
            .width(Size::px(self.width))
            .height(Size::px(HEADING_HEIGHT))
            // ui-lint: allow(only the two ends of the heading row are rounded: a per-corner radius no token names)
            .corner_radius(radius)
            .maybe(hovering(), |this| {
                this.tw(&tokens, &[bg(Paint::Desk(DeskPaint::Hover))])
            })
            .a11y_role(AccessibilityRole::ColumnHeader)
            .a11y_alt(self.heading.label.clone())
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(if self.align_end {
                        Align::End
                    } else {
                        Align::Start
                    }),
                    px(space::TABLE_PAD),
                ],
            )
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| hovering.set_if_modified(false))
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                on_sort.call(index);
            })
            .child(
                style
                    .label(&tokens, self.heading.label.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
    }
}

/// One row.
struct Row<T> {
    selected: bool,
    focused: bool,
    index: usize,
    shared: Shared<T>,
    columns: Rc<Vec<DeskColumn>>,
    widths: Rc<Vec<f32>>,
    cells: CellsFn<T>,
    row: usize,
    height: f32,
    /// Changes with the rows, so a row whose data changed is drawn again.
    version: usize,
}

impl<T> PartialEq for Row<T> {
    fn eq(&self, other: &Self) -> bool {
        self.selected == other.selected
            && self.focused == other.focused
            && self.index == other.index
            && Rc::ptr_eq(&self.columns, &other.columns)
            && Rc::ptr_eq(&self.widths, &other.widths)
            && Rc::ptr_eq(&self.cells, &other.cells)
            && self.height == other.height
            && self.version == other.version
    }
}

impl<T: 'static> Component for Row<T> {
    fn render_key(&self) -> DiffKey {
        DiffKey::U64(self.index as u64)
    }

    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let Some(row) = self.shared.rows.get(self.row) else {
            return rect().into_element();
        };
        let cells = (self.cells)(row, &tokens);
        let index = self.row;
        let shared = self.shared.clone();
        let fill = if self.selected {
            Paint::Desk(DeskPaint::Selection)
        } else if hovering() {
            Paint::Desk(DeskPaint::Hover)
        } else {
            Paint::Transparent
        };
        let ring = self.focused;
        rect()
            .component("DeskTableRow")
            .height(Size::px(self.height))
            .width(Size::fill())
            .tw(&tokens, &[rounded(Radius::Table), bg(fill)])
            .maybe(ring, |this| {
                this.tw(&tokens, &[border(Line::Edge(Paint::Accent))])
            })
            .a11y_role(AccessibilityRole::Row)
            .a11y_builder({
                let selected = self.selected;
                move |node| node.set_selected(selected)
            })
            .horizontal()
            .on_pointer_enter({
                let shared = self.shared.clone();
                let (width, height) = (self.widths.iter().sum::<f32>(), self.height);
                move |event: Event<PointerEventData>| {
                    hovering.set(true);
                    if *shared.dragging.peek() {
                        shared.select(index, Gesture::Extend);
                    }
                    if let (Some(hover), Some(key)) = (&shared.hover, shared.key_at(index)) {
                        // The row's own corner: where the pointer is in the surface less where it is in the row.
                        let (surface, within) = (event.global_location(), event.element_location());
                        hover.call(Some((
                            key,
                            AnchorRect {
                                x: (surface.x - within.x) as f32,
                                y: (surface.y - within.y) as f32,
                                width,
                                height,
                            },
                        )));
                    }
                }
            })
            .on_pointer_leave({
                let hover = self.shared.hover.clone();
                move |_| {
                    hovering.set_if_modified(false);
                    if let Some(hover) = &hover {
                        hover.call(None);
                    }
                }
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                let PointerEventData::Mouse(mouse) = event.data() else {
                    return;
                };
                shared.owner_focus();
                match mouse.button {
                    Some(MouseButton::Left) => {
                        let mut dragging = shared.dragging;
                        dragging.set_if_modified(true);
                        shared.select(
                            index,
                            Gesture::from_modifiers(crate::input::held_modifiers()),
                        );
                    }
                    Some(MouseButton::Right) => {
                        event.stop_propagation();
                        shared.open_menu(index, PanelTrigger::Pointer(point_of(&event)), false);
                    }
                    _ => {}
                }
            })
            .children(cells.into_iter().enumerate().map(|(at, cell)| {
                let column = self.columns[at];
                rect()
                    .width(Size::px(self.widths[at]))
                    .height(Size::fill())
                    .tw(
                        &tokens,
                        &[
                            flex_row(),
                            items(Align::Center),
                            justify(if column.align_end {
                                Align::End
                            } else {
                                Align::Start
                            }),
                        ],
                    )
                    .child(cell)
                    .into_element()
            }))
            .into_element()
    }
}

impl<T: 'static> Shared<T> {
    fn owner_focus(&self) {
        self.owner.request_focus();
    }
}

/// A row's text cell in `style`, one line, cut with an ellipsis, with 6 px each side (`ProcessTable.qml`: `Cell`).
pub fn table_text(tokens: &Tokens, style: TextStyle, text: impl Into<String>) -> Element {
    rect()
        .width(Size::fill())
        .tw(tokens, &[px(space::TABLE_PAD)])
        .child(
            style
                .label(tokens, text)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        )
        .into()
}

/// [`table_text`] with the text at the trailing edge, for a numeric column (`ProcessTable.qml`: `Cell`, `Text.AlignRight`).
pub fn table_text_end(tokens: &Tokens, style: TextStyle, text: impl Into<String>) -> Element {
    rect()
        .width(Size::fill())
        .tw(tokens, &[px(space::TABLE_PAD)])
        .child(
            style
                .label(tokens, text)
                .width(Size::fill())
                .text_align(TextAlign::Right)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flexible_column_takes_what_the_fixed_ones_leave_and_never_less_than_its_minimum() {
        let columns = [
            DeskColumn::flex(136.0),
            DeskColumn::fixed(76.0),
            DeskColumn::fixed(90.0),
        ];
        assert_eq!(column_widths(&columns, 500.0), vec![334.0, 76.0, 90.0]);
        assert_eq!(column_widths(&columns, 200.0), vec![136.0, 76.0, 90.0]);
    }

    #[test]
    fn the_cursor_stops_at_the_ends_and_pages_by_rows() {
        assert_eq!(table_step(Some(2), 5, &NamedKey::ArrowDown, 3), Some(3));
        assert_eq!(table_step(Some(4), 5, &NamedKey::ArrowDown, 3), Some(4));
        assert_eq!(table_step(Some(0), 5, &NamedKey::ArrowUp, 3), Some(0));
        assert_eq!(table_step(Some(1), 5, &NamedKey::End, 3), Some(4));
        assert_eq!(table_step(Some(4), 5, &NamedKey::PageUp, 3), Some(1));
        assert_eq!(table_step(None, 0, &NamedKey::Home, 3), None);
    }
}
