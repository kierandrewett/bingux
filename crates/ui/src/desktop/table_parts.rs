//! The pieces of a desktop table that a page lays out and drives itself: `DataTable.qml`'s header and
//! `TableRowSurface.qml`'s row.
//!
//! [`desk_table`](super::desk_table) is the whole table, with its own selection, keyboard cursor and scrolling, as the process and
//! service tables use it. These are the parts of a table whose rows the page owns: a press that chooses something (an exit node),
//! a row that is disabled, rows of another height, a cursor the page moves. A table of the shell is a header row and a run of
//! rows, each a line of cells at the widths of its columns. The header is 34 px high on a 6 px elevated plate; each column is a
//! button that asks to sort by it, its label muted until it is the sorted column, then the text colour and semibold. A row is a
//! rectangle of 6 px corners that shows the selection fill when it is selected, the hover fill under the pointer and a 1 px
//! accent line inside it while it has keyboard focus. A right press, or a touch that rests, opens the row's menu where it landed.
//! [`table_cell`] is the cell the QML's tables draw: one line of 12 px tabular text with 6 px on each side, cut with an ellipsis.

use freya::prelude::*;

use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::rows::{begin_row_touch, open_row_menu};
use crate::shell::menu::MenuItem;
use crate::shell::overlays::Overlays;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, use_enabled, use_tokens};
use crate::typography::{Ink, TextStyle};

/// The height of the header.
const HEADER_HEIGHT: f32 = 34.0;
/// What a sort button tells the accessibility tree before the column's name.
const SORT_BY: &str = "Sort by";

/// One column of a [`table_header`].
#[derive(Clone, Debug, PartialEq)]
pub struct TableColumn {
    /// What the column is called to the sort handler.
    pub key: String,
    /// The label shown, before the sort arrow.
    pub label: String,
    pub width: f32,
}

impl TableColumn {
    pub fn new(key: impl Into<String>, width: f32) -> Self {
        let key = key.into();
        Self {
            label: key.clone(),
            key,
            width,
        }
    }
}

/// The header of a table: its columns as sort buttons. `sorted` is the key of the sorted column; `descending` picks its arrow.
pub fn table_header(
    columns: Vec<TableColumn>,
    sorted: Option<String>,
    descending: bool,
    on_sort: impl Into<EventHandler<String>>,
) -> TableHeader {
    TableHeader {
        columns,
        sorted,
        descending,
        on_sort: on_sort.into(),
    }
}

/// See [`table_header`].
#[derive(PartialEq)]
pub struct TableHeader {
    columns: Vec<TableColumn>,
    sorted: Option<String>,
    descending: bool,
    on_sort: EventHandler<String>,
}

impl Component for TableHeader {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let last = self.columns.len().saturating_sub(1);
        let width: f32 = self.columns.iter().map(|column| column.width).sum();
        let cells = self.columns.iter().enumerate().map(|(index, column)| {
            let sorted = self.sorted.as_deref() == Some(column.key.as_str());
            let label = if sorted {
                format!(
                    "{} {}",
                    column.label,
                    if self.descending {
                        "\u{2193}"
                    } else {
                        "\u{2191}"
                    }
                )
            } else {
                column.label.clone()
            };
            let on_sort = self.on_sort.clone();
            let key = column.key.clone();
            HeaderButton {
                label,
                accessible: format!("{SORT_BY} {}", column.key),
                width: column.width,
                sorted,
                corners: (index == 0, index == last),
                on_press: EventHandler::new(move |()| on_sort.call(key.clone())),
            }
            .into_element()
        });
        rect()
            .component("TableHeader")
            .width(Size::px(width))
            .height(Size::px(HEADER_HEIGHT))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    rounded(Radius::Table),
                    bg(Paint::Desk(DeskPaint::Elevated)),
                ],
            )
            .children(cells)
    }
}

/// One column heading: a button that fills its cell with the hover layer.
#[derive(PartialEq)]
struct HeaderButton {
    label: String,
    accessible: String,
    width: f32,
    sorted: bool,
    /// Round the left corners, the right corners: the first and last column.
    corners: (bool, bool),
    on_press: EventHandler<()>,
}

impl Component for HeaderButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let lit = hovering() || focus() == Focus::Keyboard;
        let corners = match self.corners {
            (true, true) => Corners::All,
            (true, false) => Corners::Left,
            (false, true) => Corners::Right,
            (false, false) => Corners::None,
        };
        let style = TextStyle {
            ink: Ink::Desk(if self.sorted {
                DeskPaint::Text
            } else {
                DeskPaint::Muted
            }),
            ..if self.sorted {
                crate::style::DESK_CAPTION_STRONG
            } else {
                crate::style::DESK_CAPTION
            }
        };
        rect()
            .a11y_id(a11y_id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.accessible.clone())
            .width(Size::px(self.width))
            .height(Size::px(HEADER_HEIGHT))
            .tw(
                &tokens,
                &[
                    justify(Align::Center),
                    px(space::TABLE_PAD),
                    rounded_on(Radius::Table, corners, 0.0),
                    bg(if lit {
                        Paint::Desk(DeskPaint::Hover)
                    } else {
                        Paint::Transparent
                    }),
                ],
            )
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| hovering.set(false))
            .on_press(move |_| {
                on_press.call(());
                a11y_id.request_focus();
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if is_activation_key(&event.key) {
                    event.stop_propagation();
                    key_press.call(());
                }
            })
            .child(
                style
                    .label(&tokens, self.label.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
    }
}

/// A cell of a table: one line of tabular text in the width of its column, 6 px of room on each side and an ellipsis where it
/// does not fit. `ink` is the text colour; a state colour (online, offline) passes its own.
pub fn table_cell(text: impl Into<String>, width: f32, ink: DeskPaint) -> TableCell {
    TableCell {
        text: text.into(),
        width,
        ink,
    }
}

/// See [`table_cell`].
#[derive(PartialEq)]
pub struct TableCell {
    text: String,
    width: f32,
    ink: DeskPaint,
}

impl Component for TableCell {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let style = TextStyle {
            ink: Ink::Desk(self.ink),
            tabular: true,
            ..crate::style::DESK_CAPTION
        };
        rect()
            .component("TableCell")
            .width(Size::px(self.width))
            .height(Size::fill())
            .tw(&tokens, &[justify(Align::Center), px(space::TABLE_PAD)])
            .child(
                style
                    .label(&tokens, self.text.clone())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
    }
}

/// A row of a table holding `content`, `height` px tall and as wide as the table.
pub fn table_row(content: impl Into<Element>, width: f32, height: f32) -> TableRow {
    TableRow {
        content: content.into(),
        width,
        height,
        selected: false,
        current: false,
        enabled: true,
        label: String::new(),
        on_press: None,
        menu: Vec::new(),
    }
}

/// See [`table_row`].
pub struct TableRow {
    content: Element,
    width: f32,
    height: f32,
    selected: bool,
    current: bool,
    enabled: bool,
    label: String,
    on_press: Option<EventHandler<()>>,
    menu: Vec<MenuItem>,
}

/// The content is an element, which cannot be compared: the row draws again whenever its owner does.
impl PartialEq for TableRow {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl TableRow {
    /// The row is the chosen one: the selection fill.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The row is the one the arrow keys are on: the 1 px accent line, as keyboard focus draws it.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    /// A disabled row shows no hover and takes no press.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The row's accessible name.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn on_press(mut self, on_press: impl Into<EventHandler<()>>) -> Self {
        self.on_press = Some(on_press.into());
        self
    }

    /// A right press, or a touch that rests, opens `items` at the pointer.
    pub fn menu(mut self, items: Vec<MenuItem>) -> Self {
        self.menu = items;
        self
    }
}

impl Component for TableRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let press = use_press();
        let overlays = try_consume_context::<Overlays>();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let enabled = use_enabled(self.enabled);
        let focused = enabled && (self.current || focus() == Focus::Keyboard);
        let fill_paint = if self.selected {
            Paint::Desk(DeskPaint::Selection)
        } else if enabled && hovering() {
            Paint::Desk(DeskPaint::Hover)
        } else {
            Paint::Transparent
        };
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let menu = self.menu.clone();
        let touch_menu = self.menu.clone();
        rect()
            .component("TableRow")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .width(Size::px(self.width))
            .height(Size::px(self.height))
            .tw(&tokens, &[rounded(Radius::Table), bg(fill_paint)])
            .maybe(focused, |row| {
                row.tw(&tokens, &[border(Line::Edge(Paint::Accent))])
            })
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| hovering.set(false))
            .maybe(enabled, |row| {
                row.on_pointer_down(move |event: Event<PointerEventData>| {
                    if open_row_menu(overlays, &menu, &event) {
                        return;
                    }
                    begin_row_touch(press, overlays, &touch_menu, &event);
                })
                .on_global_pointer_move(move |event: Event<PointerEventData>| {
                    press.moved(&event);
                })
                .on_global_pointer_up(move |_| press.release())
                .on_press(move |event: Event<PressEventData>| {
                    if press.tap(&event) {
                        if let Some(on_press) = &on_press {
                            on_press.call(());
                        }
                        a11y_id.request_focus();
                    }
                })
                .on_key_down(move |event: Event<KeyboardEventData>| {
                    if is_activation_key(&event.key)
                        && let Some(on_press) = &key_press
                    {
                        event.stop_propagation();
                        on_press.call(());
                    }
                })
            })
            .child(self.content.clone())
    }
}
