//! The panel's tree: the bar's glass with the header and the picker over a viewport that holds the panel on show
//! (`TerminalSidebar.qml:687-860`).
//!
//! The tree reads a [`Face`] the controller writes and asks through [`Actions`]; it knows nothing of surfaces. The panels
//! the layout offers are made the first time they are shown while the sidebar is open and then kept ([`Face::loaded`]), each
//! under its own key, so the unfinished note, the task draft and the running shell survive closing, switching and
//! changing edge.

use std::cell::Cell;
use std::rc::Rc;

use bingux_ui::desktop::{AnchorRect, desktop_scope, flat_desktop_scope, pill, symbolic_icon};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::{DESK_TEXT, space};
use bingux_ui::style::{DeskPaint, IconSize, Paint};

use crate::face::{Face, SharedActions};
use crate::geometry::{BAR_HEIGHT, Edge, GAP};
use crate::panel::Panel;

/// How wide the viewport keeps from the panel's sides, and how high from its header and its far end (`:769-790`).
const VIEW_SIDE: f32 = 16.0;
const VIEW_EDGE: f32 = GAP as f32;

/// What each panel shows: its body, or nothing while it has none.
pub trait Bodies {
    /// The body of `panel`, made when it is first shown. `None`: the slot stays empty.
    fn body(&self, panel: Panel, actions: &SharedActions, face: &Face) -> Option<Element>;

    /// `panel` was shown for the first time: what its body reads starts now.
    fn loaded(&self, _panel: Panel) {}

    /// Takes what the workers of the bodies made: called by the host at the start of a turn a worker asked for.
    fn drain(&self) {}

    /// The panel's surface exists on an output: where tooltips for its rows are placed, and where the panel is in that output.
    fn attached(&self, _place: bingux_shell_panes::tooltip::Place, _parts: Rc<crate::core::Parts>) {
    }

    /// The panel's rows are no longer under the pointer: their tooltip goes.
    fn rows_gone(&self) {}
}

/// What the panel's tree is made from.
#[derive(Clone)]
pub struct Ctx {
    inner: Rc<Inner>,
}

struct Inner {
    face: Shared<Face>,
    actions: SharedActions,
    bodies: Rc<dyn Bodies>,
}

impl PartialEq for Ctx {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Ctx {
    pub fn new(face: Shared<Face>, actions: SharedActions, bodies: Rc<dyn Bodies>) -> Self {
        Self {
            inner: Rc::new(Inner {
                face,
                actions,
                bodies,
            }),
        }
    }
}

/// The panel: its fill, the divider along its inner edge, the header and the viewport.
#[derive(Clone, PartialEq)]
pub struct Sidebar {
    pub ctx: Ctx,
}

impl Component for Sidebar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let face = self.ctx.inner.face.use_value();
        let picker_at = use_hook(|| Rc::new(Cell::new(AnchorRect::default())));
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .background(Paint::Desk(DeskPaint::Bar).color(&tokens))
            .child(divider(&face))
            .child(header(&self.ctx, &face, &picker_at))
            .child(viewport(&self.ctx, &face))
    }
}

/// The 1 px divider along the panel's inner edge, from below the bar's corner join (`:716-724`): `barDivider`.
fn divider(face: &Face) -> Element {
    let tokens = use_tokens();
    let corner = face.corner as f32;
    let top = BAR_HEIGHT as f32 + corner;
    let paint = Paint::Desk(DeskPaint::BarDivider).color(&tokens);
    let line = match face.edge {
        // The inner edge is the one that faces the desktop: the left of a right panel, the right of a left one, the bottom of
        // the top one.
        Edge::Right => rect()
            .position(Position::new_absolute().top(top).left(0.0))
            .width(Size::px(1.0))
            .height(Size::fill())
            .background(paint),
        Edge::Left => rect()
            .position(Position::new_absolute().top(top).right(0.0))
            .width(Size::px(1.0))
            .height(Size::fill())
            .background(paint),
        // The top panel's divider is as wide as the output less the two corner joins.
        Edge::Top => rect()
            .position(Position::new_absolute().bottom(0.0).left(0.0))
            .width(Size::fill())
            .height(Size::px(1.0))
            .padding(Gaps::new(0.0, corner, 0.0, corner))
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(1.0))
                    .background(paint),
            ),
    };
    line.into_element()
}

/// The 32 px header: the content picker (`sidebarHeader`, `:730-768`).
fn header(ctx: &Ctx, face: &Face, picker_at: &Rc<Cell<AnchorRect>>) -> Element {
    let tokens = use_tokens();
    let (label, icon) = match face.content {
        Some(panel) => (panel.label(), panel.icon()),
        None => ("Sidebar", "sidebar-show-symbolic"),
    };
    let chevron = if face.menu_open {
        "pan-up-symbolic"
    } else {
        "pan-down-symbolic"
    };
    let glyph = |name: &str| symbolic_icon(name).size(IconSize::Control).into_element();
    let text = DESK_TEXT.label(&tokens, label).into_element();
    let actions = Rc::clone(&ctx.inner.actions);
    let at = Rc::clone(picker_at);
    let measure = Rc::clone(picker_at);
    let picker = pill([glyph(icon), text, glyph(chevron)])
        .horizontal_padding(space::BAR_PAD)
        .selected(face.menu_open)
        .on_area(move |area: AnchorRect| measure.set(area))
        .on_press(format!("Sidebar content: {label}"), move |()| {
            actions.toggle_menu(at.get());
        });
    rect()
        .width(Size::fill())
        .height(Size::px(BAR_HEIGHT as f32))
        .direction(Direction::Horizontal)
        .cross_align(Alignment::Center)
        .padding(Gaps::new(
            0.0,
            space::BAR_PAD.fixed_px() + 2.0,
            0.0,
            space::BAR_PAD.fixed_px() + 2.0,
        ))
        .child(picker)
        .into_element()
}

/// The viewport below the header: 8 px from the header and the far end, 16 px from the sides. A panel that has not been shown
/// yet has nothing in it; one that has stays, hidden while another is on show.
fn viewport(ctx: &Ctx, face: &Face) -> Element {
    let tokens = use_tokens();
    let mut area = rect()
        .width(Size::fill())
        .height(Size::fill())
        .padding(Gaps::new(VIEW_EDGE, VIEW_SIDE, VIEW_EDGE, VIEW_SIDE));
    if face.panels.is_empty() {
        // `sidebarEmptyHint` (`:798-810`): the layout names no panel.
        let hint = DESK_TEXT
            .label_filled(
                &tokens,
                "Add widgets to the saved layout",
                Paint::Desk(DeskPaint::Muted).color(&tokens),
            )
            .into_element();
        return area
            .main_align(Alignment::Center)
            .cross_align(Alignment::Center)
            .child(hint)
            .into_element();
    }
    for panel in Panel::ALL {
        if !face.loaded.contains(&panel) {
            continue;
        }
        let Some(body) = ctx.inner.bodies.body(panel, &ctx.inner.actions, face) else {
            continue;
        };
        let shown = face.content == Some(panel);
        let slot = if shown {
            rect().width(Size::fill()).height(Size::fill())
        } else {
            // Kept, not shown: no room, clipped to none and fully transparent, so nothing draws and nothing is hit (a body is
            // not told to lay itself out in no width: it would wrap into a column of one letter). The software path did not
            // honour the clip to no size, and drew that column at the viewport's edge; the opacity hides it on every path.
            rect()
                .width(Size::px(0.0))
                .height(Size::px(0.0))
                .overflow(Overflow::Clip)
                .opacity(0.0)
        };
        area = area.child(slot.key(panel.id()).child(body));
    }
    area.into_element()
}

/// The root of the panel's surface: the tree in the palette the renderer allows.
pub fn scoped(face: &Shared<Face>, ctx: &Ctx) -> Element {
    let flat = face.use_value().flat;
    let tree = Sidebar { ctx: ctx.clone() };
    if flat {
        flat_desktop_scope(tree).into_element()
    } else {
        desktop_scope(tree).into_element()
    }
}
