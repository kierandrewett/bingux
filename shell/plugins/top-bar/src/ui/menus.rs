//! The menus the bar opens: a tray item's menu (`TrayMenu.qml`) and the keyboard layouts' (`InputSourceSelector.qml`), both on the
//! desktop menu component.
//!
//! The plugin writes what to open into the model ([`BarMenus`]); [`MenuHost`], a part of the bar's root, opens the menu there,
//! because a menu belongs to the root that opens it: it takes the keyboard through that root and closes on a press outside it.

use std::rc::Rc;

use bingux_sni::{MenuEvent, MenuItem};
use bingux_ui::desktop::{
    DeskMenuAt, DeskMenuItem, desk_button, desk_menu, desk_menu_content, desk_menu_item,
    desk_menu_separator, desk_submenu,
};
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_overlays;
use bingux_ui::style::{Align, DESK_CAPTION, S1, S2, Tw, flex_col, justify, px, py, w_full};
use bingux_ui::surface::tokens_now;

use super::{Actions, Ctx};
use crate::model::{Keyboard, Panel};

/// How wide the keyboard layouts' menu is (`InputSourceSelector.qml`, `popupWidth`).
const KEYBOARD_MENU_WIDTH: f32 = 260.0;

/// The words of the line under the layouts after a selection that failed.
pub const KEYBOARD_ERROR: &str = "Could not change keyboard layout";

/// The warning colour of that line (`InputSourceSelector.qml`: `#f4a340`).
fn warning() -> Color {
    // ui-lint: allow(the failure line of the layouts menu is a fixed amber in the QML, in both schemes)
    Color::from_rgb(0xf4, 0xa3, 0x40)
}

/// The part of the bar's root that opens and closes the bar's menus.
#[derive(Clone, PartialEq)]
pub struct MenuHost {
    pub ctx: Ctx,
}

impl Component for MenuHost {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        let model = self.ctx.model();
        let serial = model.menus.read().serial;
        let mut shown = use_state(|| false);
        let ctx = self.ctx.clone();
        use_side_effect_with_deps(&serial, move |_| {
            let request = ctx.model().menus.peek().open.clone();
            match request {
                Some(menu) => {
                    shown.set(true);
                    let mut open = ctx.model().open;
                    open.set(vec![menu.panel]);
                    overlays
                        .show_desk_menu(DeskMenuAt::Below(menu.anchor), build(&menu.kind, &ctx));
                }
                None => {
                    overlays.close_desk_menu();
                    // The plugin closed the menu (Super let go, a card opening): its control is no longer selected. A card that
                    // opened in its place owns `open` and is left alone.
                    let mut open = ctx.model().open;
                    if open
                        .peek()
                        .iter()
                        .any(|panel| matches!(panel, Panel::Keyboard | Panel::Tray(_)))
                    {
                        open.set(Vec::new());
                    }
                }
            }
        });
        // A menu that closed by itself (an outside press, Escape, a row) leaves the bar's control unselected.
        let ctx = self.ctx.clone();
        use_side_effect(move || {
            let open = overlays.desk_menu_open();
            if !open && *shown.peek() {
                shown.set(false);
                let mut menus = ctx.model().menus;
                let had = menus.peek().open.is_some();
                if had {
                    let mut state = menus.peek().clone();
                    state.open = None;
                    menus.set(state);
                    let mut open = ctx.model().open;
                    open.set(Vec::new());
                }
            }
        });
        rect()
    }
}

/// What a menu of the bar is of.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuKind {
    /// The menu of the tray item `key`.
    Tray {
        key: String,
        menu: Rc<bingux_sni::Menu>,
    },
    /// The keyboard layouts, with the failure line when the last selection failed.
    Keyboard(Keyboard),
}

/// The menu a request asks for.
fn build(kind: &MenuKind, ctx: &Ctx) -> bingux_ui::desktop::DeskMenu {
    match kind {
        MenuKind::Tray { key, menu } => {
            let rows = tray_rows(&menu.root.children, key, ctx.actions());
            desk_menu(rows).name("Tray menu")
        }
        MenuKind::Keyboard(keyboard) => keyboard_menu(keyboard, ctx.actions()),
    }
}

/// The rows of a tray menu level: hidden entries are left out, a separator is a line, an entry with children opens them as a
/// page under a Back button (`TrayMenu.qml`).
pub fn tray_rows(entries: &[MenuItem], key: &str, actions: &Rc<dyn Actions>) -> Vec<DeskMenuItem> {
    entries
        .iter()
        .filter(|entry| entry.visible)
        .map(|entry| {
            if entry.separator {
                return desk_menu_separator();
            }
            // The menu component drops `&` as a mnemonic marker; a literal one is doubled so it survives.
            let label = entry.text().replace('&', "&&");
            let row = if entry.submenu || !entry.children.is_empty() {
                desk_submenu(label, tray_rows(&entry.children, key, actions))
            } else {
                let (actions, key, id) = (Rc::clone(actions), key.to_owned(), entry.id);
                desk_menu_item(label, move |()| {
                    actions.tray_menu_event(&key, id, MenuEvent::Clicked);
                })
            };
            row.checked(entry.checked()).enabled(entry.enabled)
        })
        .collect()
}

/// A line of text in a menu: 12 px, 8 px in from the sides and 4 above and below it (`InputSourceSelector.qml`).
fn note(text: String, amber: bool) -> (Element, f32) {
    let tokens = tokens_now();
    let style = DESK_CAPTION;
    let height = style.line() + 8.0;
    let label = if amber {
        style.label_filled(&tokens, text, warning())
    } else {
        style.label(&tokens, text)
    };
    let element = rect()
        .tw(
            &tokens,
            &[w_full(), px(S2), py(S1), flex_col(), justify(Align::Center)],
        )
        .child(label)
        .into_element();
    (element, height)
}

/// The layouts menu: a heading, a row for each layout with a tick on the one in use, and under them the line of a failed
/// selection.
pub fn keyboard_menu(
    keyboard: &Keyboard,
    actions: &Rc<dyn Actions>,
) -> bingux_ui::desktop::DeskMenu {
    let mut rows = Vec::new();
    let (heading, height) = note("Keyboard layout".to_owned(), false);
    rows.push(desk_menu_content(heading, height));
    for (index, source) in keyboard.sources.iter().enumerate() {
        let actions = Rc::clone(actions);
        let row = desk_menu_item(source.display_name.replace('&', "&&"), move |()| {
            actions.select_keyboard(index);
        })
        .checked(keyboard.current == Some(index))
        .enabled(!keyboard.busy);
        rows.push(row);
    }
    if keyboard.error {
        let (line, height) = note(KEYBOARD_ERROR.to_owned(), true);
        rows.push(desk_menu_content(line, height));
    }
    // The row Super+Space reached is lit, else the layout in use; the heading is the first row. A menu that Super+Space holds open
    // only shows: the window being typed in keeps the keyboard.
    let menu = desk_menu(rows)
        .compact()
        .fixed_width(KEYBOARD_MENU_WIDTH)
        .name("Keyboard layout");
    let menu = if keyboard.cycling {
        menu.passive()
    } else {
        menu
    };
    match keyboard
        .selected
        .filter(|row| *row < keyboard.sources.len())
        .or(keyboard.current)
    {
        Some(row) => menu.choice(row + 1),
        None => menu,
    }
}

/// How wide the workspace list is (`popupWidth: 240`, `WorkspaceWidget.qml:67`).
pub const WORKSPACE_LIST_WIDTH: f32 = 240.0;
/// The most the list's rows are tall before it scrolls (`Math.min(480, ...)`, `WorkspaceWidget.qml:68,76`).
pub const WORKSPACE_LIST_MOST: f32 = 480.0;
/// A row (`ActionButton.qml:30`) and the gap between rows (`spacing: 2`, `WorkspaceWidget.qml:83`).
const ROW: f32 = 36.0;
const ROW_GAP: f32 = 2.0;

/// The card's size for `count` workspaces: the rows, 480 px at most, and the popup's 16 px of padding round them.
pub fn workspace_list_size(count: usize) -> (f64, f64) {
    let rows = count as f32 * ROW + count.saturating_sub(1) as f32 * ROW_GAP;
    (
        f64::from(WORKSPACE_LIST_WIDTH),
        f64::from(rows.min(WORKSPACE_LIST_MOST) + 32.0),
    )
}

/// The workspace list (`WorkspaceWidget.qml:66-107`): a column of buttons 2 px apart, "N  Name" with the grid icon at the left of
/// each, flat except the active workspace's, which has the button surface; a row shows that workspace and closes the list. The
/// column scrolls past 480 px.
pub fn workspace_list(ctx: &Ctx) -> Element {
    let rows = ctx.model().workspaces.read().clone();
    let mut column = rect().width(Size::fill()).spacing(ROW_GAP);
    for row in &rows {
        let (actions, id) = (Rc::clone(ctx.actions()), row.id.clone());
        let mut button = desk_button(row.row_label(), move |()| actions.select_workspace(&id))
            .icon("view-grid-symbolic")
            .align_left()
            .fill_width();
        if !row.active {
            button = button.flat();
        }
        column = column.child(button);
    }
    bingux_ui::desktop::capped_scroll(column, WORKSPACE_LIST_MOST).into_element()
}
