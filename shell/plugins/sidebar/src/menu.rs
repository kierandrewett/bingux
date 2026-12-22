//! The content menu: a card under the picker with one row for each panel and the position control (`ShellPopup contentMenu`,
//! `TerminalSidebar.qml:971-1114`).
//!
//! The card is 272 px wide with its content 4 px in, so a row's corner is 16 (the card's 20 less the inset). The rows are
//! 36 px high and 2 px apart, a 1 px rule with 4 px above and below sets the position control apart, and the control is a
//! segmented rail 40 px high with one panel icon turned to each edge.
//!
//! "Pop out window" is not a row: a plugin cannot make a window (`design/surfaces/sidebar.md`, "Pop-out").

use std::rc::Rc;

use bingux_ui::controls::SegmentGlyph;
use bingux_ui::desktop::{
    ChromeDraw, desk_button, desktop_scope, flat_desktop_scope, popup_card, segment_rail,
};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::DESK_CAPTION_STRONG;
use bingux_ui::style::{DeskPaint, Paint, S1, TextSize};

use crate::face::{Face, SharedActions};
use crate::geometry::Edge;

/// The card's width: the lower bound of `contentMenu.popupWidth`, which is the only part of that formula that still evaluates.
pub const WIDTH: f32 = 272.0;
/// The content's inset from the card's edge (`contentPadding`).
const INSET: f32 = 4.0;
const ROW: f32 = 36.0;
const GAP: f32 = 2.0;
/// A rule's room: 1 px with 4 above and 4 below.
const RULE: f32 = 9.0;
const CONTROL: f32 = 40.0;
const CONTROL_MARGIN: f32 = 4.0;
/// The label above the control: its margin of 2 above and below.
const LABEL_MARGIN: f32 = 2.0;
/// The corner of a row: the card's 20 less the inset.
const ROW_CORNER: f32 = 16.0;

/// The height of the label's line.
fn label_height() -> f32 {
    TextSize::Dense.px() * DESK_CAPTION_STRONG.leading + 2.0 * LABEL_MARGIN
}

/// The card's height with `rows` rows: the rows, a rule, the label, the control and the rule after it, 2 px apart, in the inset.
pub fn height(rows: usize) -> f32 {
    let children = rows + 4;
    let content = rows as f32 * ROW + RULE + label_height() + CONTROL + RULE;
    content + GAP * (children as f32 - 1.0) + 2.0 * INSET
}

/// The card: what a popup of the content menu draws.
#[derive(Clone)]
pub struct MenuRoot {
    pub face: Shared<Face>,
    pub actions: SharedActions,
}

impl PartialEq for MenuRoot {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.actions, &other.actions)
    }
}

impl Component for MenuRoot {
    fn render(&self) -> impl IntoElement {
        let face = self.face.use_value();
        let card = popup_card(content(&face, &self.actions))
            .draw(ChromeDraw::Host)
            .width_px(WIDTH)
            .inset(S1);
        if face.flat {
            flat_desktop_scope(card).into_element()
        } else {
            desktop_scope(card).into_element()
        }
    }
}

fn rule() -> Element {
    let tokens = use_tokens();
    rect()
        .width(Size::fill())
        .height(Size::px(1.0))
        .margin(Gaps::new(4.0, 0.0, 4.0, 0.0))
        .background(Paint::Desk(DeskPaint::BarDivider).color(&tokens))
        .into_element()
}

fn content(face: &Face, actions: &SharedActions) -> Element {
    let tokens = use_tokens();
    let mut column = rect()
        .width(Size::fill())
        .direction(Direction::Vertical)
        .spacing(GAP);
    for panel in &face.panels {
        let (choose, panel) = (Rc::clone(actions), *panel);
        let row = desk_button(panel.label(), move |()| choose.select(panel))
            .icon(panel.icon())
            .flat()
            .align_left()
            .fill_width()
            .selected(face.content == Some(panel))
            .corner(ROW_CORNER)
            .height(ROW);
        column = column.child(row);
    }
    let label = DESK_CAPTION_STRONG
        .label_filled(
            &tokens,
            "Sidebar position",
            Paint::Desk(DeskPaint::Muted).color(&tokens),
        )
        .into_element();
    let at = Rc::clone(actions);
    let options = Edge::ALL
        .iter()
        .map(|edge| (edge.name().to_owned(), edge.menu_label().to_owned()))
        .collect();
    let glyphs = Edge::ALL
        .iter()
        .map(|edge| SegmentGlyph {
            name: "sidebar-show-symbolic".to_owned(),
            degrees: edge.glyph_degrees(),
        })
        .collect();
    let control = segment_rail(options, face.edge.name(), move |name: String| {
        if let Some(edge) = Edge::named(&name) {
            at.set_edge(edge);
        }
    })
    .icons(glyphs)
    .sized(WIDTH - 2.0 * INSET - 2.0 * CONTROL_MARGIN, CONTROL);
    column
        .child(rule())
        .child(
            rect()
                .width(Size::fill())
                .margin(Gaps::new(LABEL_MARGIN, 0.0, LABEL_MARGIN, 8.0))
                .child(label),
        )
        .child(
            rect()
                .width(Size::fill())
                .margin(Gaps::new(0.0, CONTROL_MARGIN, 0.0, CONTROL_MARGIN))
                .child(control),
        )
        .child(rule())
        .into_element()
}
