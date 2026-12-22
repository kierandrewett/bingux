//! The card's tree: the input row, the message under it and the list of rows, drawn from a [`CardView`].
//!
//! The tree holds no state of the search. What a person typed or clicked in it goes to the model as a [`Msg`] in a [`Bus`], and
//! the model's answer comes back as a new view. The list is not scrolled by the tree: it draws the rows at the offset the view
//! gives, and the content in front of the root does the hit testing, so a row is as tall in the model as it is here.

use std::cell::RefCell;
use std::rc::Rc;

use bingux_ui::desktop::{
    AnchorRect, CARD_INSET, ChromeDraw, DeskMenuAt, EDGE_INSET, FieldAction, FieldReading,
    PaneAction, PaneView, RowKind, desk_menu, desk_menu_item, desktop_scope, flat_desktop_scope,
    icon_burst, popup_card, search_input, search_preview, search_row, state_message, symbolic_icon,
};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_overlays;
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_CAPTION_STRONG, DeskPaint, IconSize, Paint, S0_5, S1, S2, Tw,
    flex_col, flex_row, gap, items,
};
use bingux_ui::typography::Ink;

use crate::layout::{FAILURE, HEADER};
use crate::preview_card::PaneData;
use crate::view::{BodyView, CardView, RowView};
use crate::words;

/// What the tree tells the model.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The text changed (typing, the clear button).
    Text(String),
    /// The input's caret, selection or focus changed.
    Reading(FieldReading),
    /// "Try again" was pressed.
    TryAgain,
    /// A control of the preview pane was pressed.
    Pane(PaneAction),
    /// Ctrl and the wheel turned this many notches over the card.
    Zoom(f64),
    /// Ctrl+0.
    ResetZoom,
    /// The pointer arrived at the clear button (its box in the card) or left it.
    ClearHover(Option<AnchorRect>),
    /// The preview pane's viewport scrolled or changed size.
    View(PaneView),
    /// "Open" of the application menu was chosen.
    MenuOpen,
    /// "Pin to dock" (`true`) or "Unpin from dock" (`false`) of the application menu was chosen.
    MenuPin(bool),
}

/// Where the tree's messages wait for the next turn of the plugin.
#[derive(Clone, Default)]
pub struct Bus(Rc<RefCell<Vec<Msg>>>);

impl Bus {
    pub fn push(&self, message: Msg) {
        self.0.borrow_mut().push(message);
    }

    pub fn take(&self) -> Vec<Msg> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

impl PartialEq for Bus {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// A request for the application menu: where it opens in the card, what its second row says, and how big the output is.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuAsk {
    /// Numbers the requests, so that the same place twice is two menus.
    pub serial: u64,
    pub at: (f32, f32),
    /// The application is on the dock: the row says "Unpin from dock".
    pub pinned: bool,
    pub output: (f32, f32),
}

/// An action for the input, numbered so that the same action twice is two.
pub type Edit = Option<(u64, FieldAction)>;

/// The card's root.
pub fn root(
    view: Shared<CardView>,
    edit: Shared<Edit>,
    menu: Shared<Option<MenuAsk>>,
    bus: Bus,
    flat: Shared<bool>,
    width: f32,
) -> impl IntoElement {
    let card = Card {
        view: view.use_value(),
        edit: edit.use_value(),
        menu: menu.use_value(),
        bus,
        width,
    };
    if flat.use_value() {
        flat_desktop_scope(card).into_element()
    } else {
        desktop_scope(card).into_element()
    }
}

#[derive(PartialEq)]
struct Card {
    view: CardView,
    edit: Edit,
    menu: Option<MenuAsk>,
    bus: Bus,
    width: f32,
}

impl Component for Card {
    fn render(&self) -> impl IntoElement {
        let tokens = bingux_ui::surface::use_tokens();
        let query = use_state(String::new);
        let actions = use_state::<Option<FieldAction>>(|| None);
        // The callback is made once, with the first render's captures: what it acts on is what the dependency carries.
        use_side_effect_with_deps(&self.edit.clone(), move |edit: &Edit| {
            if let Some((_, action)) = edit.clone() {
                let mut actions = actions;
                actions.set(Some(action));
            }
        });
        let overlays = use_overlays();
        let menu_bus = self.bus.clone();
        use_side_effect_with_deps(&self.menu.clone(), move |ask: &Option<MenuAsk>| {
            if let Some(ask) = ask.clone() {
                let (open, pin) = (menu_bus.clone(), menu_bus.clone());
                let pinned = ask.pinned;
                let menu = desk_menu(vec![
                    desk_menu_item(words::OPEN, move |()| open.push(Msg::MenuOpen)),
                    desk_menu_item(if pinned { words::UNPIN } else { words::PIN }, move |()| {
                        pin.push(Msg::MenuPin(!pinned))
                    }),
                ])
                .output(ask.output.0, ask.output.1)
                .name(words::APPLICATION_MENU);
                overlays.show_desk_menu(DeskMenuAt::Desktop(ask.at), menu);
            }
        });
        let typed = self.bus.clone();
        let read = self.bus.clone();
        let hover = self.bus.clone();
        let input = search_input(query)
            .placeholder(self.view.placeholder.clone())
            .hint(self.view.hint.clone())
            .status(self.view.status.clone())
            .label(words::PLACEHOLDER)
            .clear_label(words::CLEAR)
            .read_only(self.view.read_only)
            .actions(actions)
            .on_change(move |text: String| typed.push(Msg::Text(text)))
            .on_reading(move |reading: FieldReading| read.push(Msg::Reading(reading)))
            .on_clear_hover(move |anchor: Option<AnchorRect>| hover.push(Msg::ClearHover(anchor)));
        let mut column = rect()
            .width(Size::fill())
            .tw(&tokens, &[flex_col(), gap(S1)])
            .child(input);
        if let Some(body) = &self.view.body {
            column = column.child(body_message(body, &self.bus));
        }
        if !self.view.rows.is_empty() {
            column = column.child(list(&self.view, &tokens));
        }
        popup_card(column)
            .draw(ChromeDraw::Host)
            .surface(DeskPaint::Overlay)
            .width_px(self.width)
            .inset(CARD_INSET)
    }
}

/// The message under the field.
fn body_message(body: &BodyView, bus: &Bus) -> Element {
    let mut message = state_message(body.tone, body.icon, body.title.clone());
    if !body.detail.is_empty() {
        message = message.detail(body.detail.clone());
    }
    if let Some(action) = body.action {
        let bus = bus.clone();
        message = message.action(action, move |()| bus.push(Msg::TryAgain));
    }
    message.into_element()
}

/// The rows, clipped to the list's height and drawn at the scroll offset.
fn list(view: &CardView, tokens: &bingux_ui::theme::Tokens) -> Element {
    let rows: Vec<Element> = view.rows.iter().map(|row| row_box(row, tokens)).collect();
    rect()
        .width(Size::fill())
        .height(Size::px(view.list_height as f32))
        .tw(tokens, &[bingux_ui::style::clip()])
        .child(
            rect()
                .width(Size::fill())
                .position(
                    Position::new_absolute()
                        .top(-(view.scroll as f32))
                        .left(0.0),
                )
                .tw(tokens, &[flex_col(), gap(S0_5)])
                .children(rows),
        )
        .into_element()
}

/// One row with its header above and its failure line under it.
fn row_box(row: &RowView, tokens: &bingux_ui::theme::Tokens) -> Element {
    let header = if row.header.is_some() {
        HEADER as f32
    } else {
        0.0
    };
    let mut slot = rect()
        .key(row.id.clone())
        .width(Size::fill())
        .height(Size::px(row.box_height() as f32));
    if let Some(label) = &row.header {
        slot = slot.child(
            rect()
                .position(Position::new_absolute().top(3.0).left(14.0))
                .child(
                    DESK_CAPTION_STRONG
                        .label(tokens, label.clone())
                        .max_lines(1),
                ),
        );
    }
    let mut face = search_row(row.kind)
        .icon(row.icon.clone())
        .title(row.title.clone())
        .subtitle(row.subtitle.clone())
        .provider(row.provider.clone())
        .engine(row.engine.clone())
        .selected(row.selected)
        .enabled(row.enabled)
        .preview(row.preview.clone())
        .entrance(row.entrance)
        .name(row.name.clone());
    if let Some(rest) = &row.rest_subtitle {
        face = face.rest_subtitle(rest.clone());
    }
    if let Some(offset) = row.subtitle_offset {
        face = face.subtitle_scrolled(offset);
    }
    slot = slot.child(
        rect()
            .position(Position::new_absolute().top(header).left(0.0))
            .width(Size::fill())
            .child(face),
    );
    if let Some(message) = &row.failure {
        let top = header + row.kind.height();
        slot = slot.child(
            rect()
                .position(Position::new_absolute().top(top).left(14.0))
                .width(Size::fill())
                .height(Size::px(FAILURE as f32))
                .tw(tokens, &[flex_row(), items(Align::Center), gap(S2)])
                .child(
                    symbolic_icon("dialog-error-symbolic")
                        .size(IconSize::Text)
                        .paint(Paint::Desk(DeskPaint::Danger)),
                )
                .child(
                    DESK_CAPTION
                        .in_ink(Ink::Desk(DeskPaint::Text))
                        .label(tokens, message.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
        );
    }
    let _ = RowKind::Standard;
    slot.into_element()
}

/// The preview pane's root: the pane on a card of the card's glass.
pub fn pane_root(
    data: Shared<PaneData>,
    bus: Bus,
    flat: Shared<bool>,
    size: (f32, f32),
) -> impl IntoElement {
    let pane = Pane {
        data: data.use_value(),
        bus,
        size,
    };
    if flat.use_value() {
        flat_desktop_scope(pane).into_element()
    } else {
        desktop_scope(pane).into_element()
    }
}

#[derive(PartialEq)]
struct Pane {
    data: PaneData,
    bus: Bus,
    size: (f32, f32),
}

impl Component for Pane {
    fn render(&self) -> impl IntoElement {
        let data = &self.data;
        let bus = self.bus.clone();
        let scrolled = self.bus.clone();
        let pane = search_preview(data.title.clone())
            .icon(data.icon.clone())
            .summary(data.summary.clone())
            .body(data.body.clone())
            .light(data.light)
            .zoom(data.zoom)
            .label(data.label.clone())
            .facts(data.facts.clone())
            .information_open(data.information_open)
            .controls_enabled(data.controls_enabled)
            .height(self.size.1 - 2.0)
            .file(data.file.clone())
            .switching(data.switching)
            .output(data.output.0, data.output.1)
            .on_view(move |view: PaneView| scrolled.push(Msg::View(view)))
            .on_action(move |action: PaneAction| bus.push(Msg::Pane(action)));
        popup_card(pane)
            .draw(ChromeDraw::Host)
            .surface(DeskPaint::Overlay)
            .width_px(self.size.0)
            .inset(EDGE_INSET)
    }
}

/// The launch effect's root: the activated row's icon growing away.
pub fn burst_root(
    icon: bingux_ui::desktop::RowIcon,
    edge: f32,
    flat: Shared<bool>,
) -> impl IntoElement {
    let burst = icon_burst(icon, edge);
    if flat.use_value() {
        flat_desktop_scope(burst).into_element()
    } else {
        desktop_scope(burst).into_element()
    }
}
