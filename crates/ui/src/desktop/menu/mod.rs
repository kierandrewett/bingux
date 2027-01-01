//! The shell's menu: `TrayMenu.qml` and `DockAppMenu.qml` on the card of `ShellPopup.qml`.
//!
//! One component draws every menu of the shell: the desktop's right-click menu, the dock's app,
//! folder, point and window-action menus, the tray menus and the window menu. They are the same
//! card (`popup_card`, 20 px corners, 8 px of inset) holding rows 38 px high, and the QML builds
//! them two ways that this component keeps as two [`MenuLayout`]s:
//!
//! - [`MenuLayout::List`] is `TrayMenu.qml`: a list of plain rows, a tick for a checked row, a
//!   separator of 9 px, the keyboard highlight as the hover fill, and a submenu as a **page** that
//!   slides in over the same card under a Back button (not a second card). The desktop menu, the
//!   dock's point menus, the window menu and the tray menus are this.
//! - [`MenuLayout::Stack`] is `DockAppMenu.qml`: a column of rows that may carry an icon, a
//!   spinner, buttons ("⋯" and "×"), section headers and a thinner separator, the keyboard
//!   highlight as a 2 px accent line, and a fixed width.
//!
//! The model is [`DeskMenuItem`]; the menu is [`desk_menu`]; a surface opens it with
//! [`Overlays::show_desk_menu`](crate::shell::Overlays::show_desk_menu) at a [`DeskMenuAt`]. The
//! menu goes through the same popup path as every bingux-ui menu: a root with a popup backend
//! (the host's `EmbedPopups`) draws the card in a surface of its own and keeps the keyboard; a
//! root without one draws the card inside itself. Rows light under the pointer in the popup's root,
//! and the keys the host sends to the opener walk the rows (see `embed/tests.rs`).
//!
//! # Motion
//!
//! The card opens 160 ms (80 ms for a menu at a point) along out cubic, scaling from 0.9 and
//! fading in, about [`MenuMotion::origin`]; it closes in 120 ms by fading only
//! (`ShellPopup.qml:141-169`). A popup whose node the host moves is described by
//! [`DeskMenu::motion`]. A host that can set a node's pivot scales it about the origin; one that
//! cannot (Gnoblin pivots a node about its middle) asks for [`MenuMotion::without_pivot`], which
//! fades only: the scale would grow the card from the wrong point. A menu drawn inside its root
//! scales about the origin itself.
//!
//! A stack follows its rows: when the opener shows it again with rows that came or went, the card takes 240 ms along out
//! cubic to its new width and height ([`DeskMotion::MenuResize`](crate::style::DeskMotion), `DockAppMenu.qml:55-67`), and the
//! popup backend places it again at each step, so it keeps the edge it hangs from. A list's page change is not animated.

mod layer;
mod nav;
mod view;

use std::rc::Rc;

use freya::prelude::*;

use super::{AnchorRect, Reveal};
use crate::controls::path_label::text_width;
use crate::popup_windows::place::{Adjust, Edge, Insets, PopupRequest, PopupReveal};
use crate::shell::panel::PanelRect;
use crate::style::desktop::DESK_TEXT;
use crate::style::{Curve, Desk, DeskMotion};
use crate::theme::Tokens;

pub(crate) use layer::{DeskMenuLayer, DeskMenuOpen};
pub(crate) use nav::DeskNav;
pub use view::{DeskMenuCard, desk_menu_card};

/// Heights, paddings and widths of the menus, each from its line of the QML.
pub(crate) mod dim {
    use crate::style::Space;

    /// A row (`TrayMenu.qml:221`, `DockAppMenu.qml:289`).
    pub(crate) const ROW: f32 = 38.0;
    /// A separator row of a list (`TrayMenu.qml:221`).
    pub(crate) const SEPARATOR: f32 = 9.0;
    /// A separator of a stack: `Theme.gap` (`DockAppMenu.qml:468`).
    pub(crate) const STACK_SEPARATOR: f32 = 8.0;
    /// The space between rows (`TrayMenu.qml:292`, `DockAppMenu.qml:105`).
    pub(crate) const GAP: f32 = 2.0;
    /// The card's inset: `Theme.gap` (`TrayMenu.qml:36`).
    pub(crate) const INSET: f32 = 8.0;
    /// A row's padding, and a compact row's (`TrayMenu.qml:224-225`).
    pub(crate) const PAD: f32 = 12.0;
    pub(crate) const PAD_COMPACT: f32 = 10.0;
    /// The check column of a row that is not compact (`TrayMenu.qml:247`).
    pub(crate) const CHECK_COLUMN: f32 = 18.0;
    /// The tick of a compact row (`TrayMenu.qml:262`).
    pub(crate) const TICK: f32 = 14.0;
    /// The paddings as spacing tokens: a row's 12, a compact row's 10 and a separator's 6 on each
    /// side.
    pub(crate) const SPACE_PAD: Space = Space::new(PAD, PAD);
    pub(crate) const SPACE_COMPACT: Space = Space::new(PAD_COMPACT, PAD_COMPACT);
    pub(crate) const SPACE_SEPARATOR: Space = Space::new(PAD / 2.0, PAD / 2.0);
    /// The narrowest a measured menu is (`TrayMenu.qml:33`).
    pub(crate) const MIN_WIDTH: f32 = 220.0;
    /// The share of the output's width a measured menu may take (`TrayMenu.qml:24`).
    pub(crate) const WIDTH_SHARE: f32 = 0.30;
    /// The limit when there is no output (`TrayMenu.qml:24`).
    pub(crate) const WIDTH_LIMIT: f32 = 576.0;
    /// The tallest a list is (`TrayMenu.qml:37`).
    pub(crate) const MAX_HEIGHT: f32 = 620.0;
    /// The Back button of a submenu page: its 36 px and the 4 px under it (`TrayMenu.qml:273-282`).
    pub(crate) const BACK: f32 = 36.0;
    pub(crate) const BACK_SPACE: f32 = 4.0;
    /// A button on a window row (`DockAppMenu.qml:329-330`).
    pub(crate) const BUTTON: f32 = 28.0;
    /// A section header's room under its text (`DockAppMenu.qml:448`).
    pub(crate) const SECTION_EXTRA: f32 = 4.0;
    /// The room an output keeps clear of a menu at its sides (`Theme.gap`, `ShellPopup.qml:243`).
    pub(crate) const SCREEN_GAP: f32 = 8.0;
    /// The bar and the gap below it: no menu starts above (`ShellPopup.qml:52`).
    pub(crate) const SAFE_TOP: f32 = 40.0;
    /// The dock's exclusive height and the gap above it: no menu ends below (`ShellPopup.qml:53`).
    pub(crate) const SAFE_BOTTOM: f32 = 112.0;
    /// A point menu keeps this far from the point that opened it (`DockPointMenu.qml:12`).
    pub(crate) const POINT_GAP: f32 = 1.0;
    /// How far a menu opens from the anchor it hangs from (`ShellPopup.qml:48`).
    pub(crate) const ANCHOR_GAP: f32 = 8.0;
}

/// How a menu is built: the list of `TrayMenu.qml` or the column of `DockAppMenu.qml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuLayout {
    /// Rows of one height in a list; a submenu is a page of the same card.
    #[default]
    List,
    /// A column of rows, sections and buttons; no pages.
    Stack,
}

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Action,
    Separator,
    Section,
    Content,
}

/// The glyph of a button at the end of a row (`DockAppMenu.qml:346-352,383-399`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowGlyph {
    /// "⋯", 16 px: the window's own menu.
    More,
    /// "×", 22 px: closes what the row stands for.
    Close,
}

/// A button at the end of a row: 28 px square, lit by the pressed fill under the pointer.
#[derive(Clone, PartialEq)]
pub struct DeskRowButton {
    pub(crate) glyph: RowGlyph,
    pub(crate) name: String,
    pub(crate) busy: bool,
    pub(crate) on_press: EventHandler<()>,
}

/// A button of `glyph` named `name` (its accessible name) that runs `on_press`. The menu stays
/// open: a button that closes it closes the menu itself.
pub fn desk_row_button(
    glyph: RowGlyph,
    name: impl Into<String>,
    on_press: impl Into<EventHandler<()>>,
) -> DeskRowButton {
    DeskRowButton {
        glyph,
        name: name.into(),
        busy: false,
        on_press: on_press.into(),
    }
}

impl DeskRowButton {
    /// A spinner in place of the glyph, while what the button asked for is under way
    /// (`DockAppMenu.qml:383-399`).
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
}

/// One row of a menu. Build with [`desk_menu_item`], [`desk_submenu`], [`desk_menu_separator`],
/// [`desk_menu_section`] or [`desk_menu_content`].
#[derive(Clone, PartialEq)]
pub struct DeskMenuItem {
    pub(crate) kind: Kind,
    pub(crate) label: String,
    pub(crate) enabled: bool,
    pub(crate) checked: bool,
    pub(crate) icon: Option<String>,
    pub(crate) selected: bool,
    pub(crate) loading: bool,
    pub(crate) submenu: Option<Vec<DeskMenuItem>>,
    pub(crate) on_press: EventHandler<()>,
    pub(crate) buttons: Vec<DeskRowButton>,
    pub(crate) content: Option<(Element, f32)>,
}

fn item(kind: Kind, label: String) -> DeskMenuItem {
    DeskMenuItem {
        kind,
        label,
        enabled: kind == Kind::Action,
        checked: false,
        icon: None,
        selected: false,
        loading: false,
        submenu: None,
        on_press: EventHandler::new(|_: ()| {}),
        buttons: Vec::new(),
        content: None,
    }
}

/// A row labelled `label` that runs `on_press` after the menu closes. A `&` before a letter is
/// a mnemonic marker the QML drops (`TrayMenu.qml:223`), and so is it here.
pub fn desk_menu_item(
    label: impl Into<String>,
    on_press: impl FnMut(()) + 'static,
) -> DeskMenuItem {
    DeskMenuItem {
        on_press: EventHandler::new(on_press),
        ..item(Kind::Action, label.into())
    }
}

/// A row that opens `items` as a page of the same card, under a Back button, with an arrow at its
/// end (`TrayMenu.qml:149-154`).
pub fn desk_submenu(label: impl Into<String>, items: Vec<DeskMenuItem>) -> DeskMenuItem {
    DeskMenuItem {
        submenu: Some(items),
        ..item(Kind::Action, label.into())
    }
}

/// A line between groups of rows: 9 px in a list, 8 px in a stack.
pub fn desk_menu_separator() -> DeskMenuItem {
    item(Kind::Separator, String::new())
}

/// A muted heading over a group of rows of a stack (`DockAppMenu.qml:444-465`).
pub fn desk_menu_section(label: impl Into<String>) -> DeskMenuItem {
    item(Kind::Section, label.into())
}

/// Whole-width content that is not a row, `height` px tall: the media controls and the
/// notifications of the dock's app menu. The keyboard skips it.
pub fn desk_menu_content(content: impl Into<Element>, height: f32) -> DeskMenuItem {
    DeskMenuItem {
        content: Some((content.into(), height)),
        ..item(Kind::Content, String::new())
    }
}

impl DeskMenuItem {
    /// Greys the row: muted label, no hover, no press and no stop for the arrows.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    /// Whether the row can be chosen.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A tick in the accent colour: before the label in a list, after it in a compact one
    /// (`TrayMenu.qml:245-265`). A list that is not compact keeps the column on every row.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// The icon of an application, 16 px, before the label of a stack's row
    /// (`DockAppMenu.qml:300-305`).
    pub fn icon(mut self, app_icon: impl Into<String>) -> Self {
        self.icon = Some(app_icon.into());
        self
    }

    /// The label in the accent colour and the medium weight: the active window
    /// (`DockAppMenu.qml:316,320`).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// An accent spinner in place of the icon and a muted label, for a row that is still being
    /// made (`DockAppMenu.qml:306-316`).
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// A button at the end of the row.
    pub fn button(mut self, button: DeskRowButton) -> Self {
        self.buttons.push(button);
        self
    }

    /// Whether the arrows stop on the row.
    pub(crate) fn navigable(&self) -> bool {
        self.kind == Kind::Action && self.enabled
    }

    /// The label as the QML draws it: `&x` is `x` (`TrayMenu.qml:223`).
    pub(crate) fn text(&self) -> String {
        strip_mnemonics(&self.label)
    }
}

/// `text.replace(/&(.)/g, "$1")`.
pub(crate) fn strip_mnemonics(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '&' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Where a menu's card is open about when it scales in (`ShellPopup.revealOriginX/Y`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RevealOrigin {
    /// The middle of the top edge: a menu that hangs from a bar (`ShellPopup.qml:97-98`).
    #[default]
    TopCentre,
    /// The top left corner: a menu at a point (`DockPointMenu.qml:19-20`).
    TopLeft,
    /// The middle of the bottom edge: the menu over the dock (`DockAppMenu.qml:45`).
    BottomCentre,
}

/// Where a menu opens. The point or the rectangle is in the coordinates of the root that opens
/// the menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DeskMenuAt {
    /// The desktop's menu: its top left corner at the pointer, slid in from an edge that is too
    /// near, never flipped (`DesktopMenu.qml:15-16`).
    Desktop((f32, f32)),
    /// A menu of the dock or a window: 1 px clear of the point so a second click cannot land on a
    /// row, flipped to the other side of the point at an edge (`DockPointMenu.qml:12-16`).
    Point((f32, f32)),
    /// A menu that hangs from a control of a bar: 8 px under it, its right edge on the control's
    /// (`ShellPopup.qml:48,90-91`, `AlignRight`).
    Below(AnchorRect),
    /// A menu over a dock tile: 8 px above it, centred on it (`DockAppMenu.qml:40-41`).
    Above(AnchorRect),
}

/// The bar and the dock keep a menu out of their room, and an output's sides keep it 8 px in:
/// `ShellPopup.qml:243-244`.
pub const SAFE_AREA: Insets = Insets {
    left: dim::SCREEN_GAP,
    top: dim::SAFE_TOP,
    right: dim::SCREEN_GAP,
    bottom: dim::SAFE_BOTTOM,
};

impl DeskMenuAt {
    /// The reveal origin a menu opened here has unless it says otherwise.
    pub fn reveal(self) -> RevealOrigin {
        match self {
            Self::Desktop(_) | Self::Point(_) => RevealOrigin::TopLeft,
            Self::Below(_) => RevealOrigin::TopCentre,
            Self::Above(_) => RevealOrigin::BottomCentre,
        }
    }

    /// The popup request for a card of `size`: anchor, edge and gravity as `xdg_positioner` has
    /// them, what may flip or slide, and the room the shell keeps clear ([`SAFE_AREA`]).
    pub fn request(self, size: (f32, f32)) -> PopupRequest {
        let slide = Adjust {
            flip_x: false,
            flip_y: false,
            slide_x: true,
            slide_y: true,
        };
        // A menu over the dock stops at the dock's top, which the tile it hangs from already is:
        // it is only kept under the bar (`DockAppMenu.qml:44`).
        let mut keep_clear = SAFE_AREA;
        let (anchor, edge, gravity, adjust) = match self {
            Self::Desktop((x, y)) => (
                PanelRect {
                    x,
                    y,
                    width: 1.0,
                    height: 1.0,
                },
                Edge::TopLeft,
                Edge::BottomRight,
                slide,
            ),
            Self::Point((x, y)) => (
                // The card's corner is 1 px from the point on whichever side has room: the
                // anchor is 2 px wide, so the flipped card's edge is 1 px on the other side.
                PanelRect {
                    x: x - dim::POINT_GAP,
                    y: y - dim::POINT_GAP,
                    width: 2.0 * dim::POINT_GAP,
                    height: 2.0 * dim::POINT_GAP,
                },
                Edge::BottomRight,
                Edge::BottomRight,
                Adjust::ALL,
            ),
            Self::Below(anchor) => (
                PanelRect {
                    x: anchor.x,
                    y: anchor.y,
                    width: anchor.width,
                    height: anchor.height + dim::ANCHOR_GAP,
                },
                Edge::BottomRight,
                Edge::BottomLeft,
                slide,
            ),
            Self::Above(anchor) => {
                keep_clear.bottom = 0.0;
                (
                    PanelRect {
                        x: anchor.x,
                        y: anchor.y - dim::ANCHOR_GAP,
                        width: anchor.width,
                        height: anchor.height + dim::ANCHOR_GAP,
                    },
                    Edge::Top,
                    Edge::Top,
                    slide,
                )
            }
        };
        PopupRequest {
            anchor,
            edge,
            gravity,
            adjust,
            size,
            keep_clear,
            reveal: None,
        }
    }
}

/// How a card opens and closes, as numbers a host plays on the node that holds it
/// (`ShellPopup.qml:141-169`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuMotion {
    /// The point of the card, in the card's own pixels, that the scale is about.
    pub origin: (f32, f32),
    /// The scale the card opens from: [`Desk::POPUP_INITIAL_SCALE`], or 1 with no pivot.
    pub from_scale: f32,
    /// How long it takes to open, 0 under reduced motion.
    pub open_ms: u64,
    /// How long it takes to close: a fade only.
    pub close_ms: u64,
}

impl MenuMotion {
    /// The card `elapsed_ms` into opening: scale and opacity grow together along out cubic.
    pub fn open_at(&self, elapsed_ms: f32) -> Reveal {
        if self.open_ms == 0 {
            return Reveal {
                scale: 1.0,
                opacity: 1.0,
            };
        }
        let progress = Curve::OutCubic.at(elapsed_ms / self.open_ms as f32);
        Reveal {
            scale: self.from_scale + (1.0 - self.from_scale) * progress,
            opacity: progress,
        }
    }

    /// The card `elapsed_ms` into closing: it keeps its size and fades out.
    pub fn close_at(&self, elapsed_ms: f32) -> Reveal {
        if self.close_ms == 0 {
            return Reveal {
                scale: 1.0,
                opacity: 0.0,
            };
        }
        let progress = Curve::OutCubic.at(elapsed_ms / self.close_ms as f32);
        Reveal {
            scale: 1.0,
            opacity: 1.0 - progress,
        }
    }

    /// How a host that draws the card as a node of its own reveals it: about `origin` (as fractions of `size`), from
    /// [`from_scale`](Self::from_scale), over [`open_ms`](Self::open_ms).
    pub fn reveal(&self, size: (f32, f32)) -> PopupReveal {
        PopupReveal {
            origin: (
                self.origin.0 / size.0.max(1.0),
                self.origin.1 / size.1.max(1.0),
            ),
            from_scale: self.from_scale,
            open_ms: self.open_ms,
        }
    }

    /// The same motion for a host whose nodes cannot pivot about a point of their own: it fades
    /// in at full size, since a scale about the node's middle would grow the card from the
    /// wrong place.
    pub fn without_pivot(self) -> Self {
        Self {
            from_scale: 1.0,
            ..self
        }
    }
}

/// A menu: its rows and how they are laid out. Build with [`desk_menu`].
#[derive(Clone, PartialEq)]
pub struct DeskMenu {
    pub(crate) items: Rc<[DeskMenuItem]>,
    pub(crate) layout: MenuLayout,
    pub(crate) compact: bool,
    pub(crate) width: Option<f32>,
    pub(crate) output: Option<(f32, f32)>,
    pub(crate) max_height: Option<f32>,
    pub(crate) reveal: Option<RevealOrigin>,
    pub(crate) open_ms: Option<u64>,
    pub(crate) name: String,
    pub(crate) choice: Option<usize>,
    pub(crate) passive: bool,
}

/// A menu of `items`: the list of `TrayMenu.qml` unless [`DeskMenu::stack`] says otherwise.
pub fn desk_menu(items: Vec<DeskMenuItem>) -> DeskMenu {
    DeskMenu {
        items: items.into(),
        layout: MenuLayout::List,
        compact: false,
        width: None,
        output: None,
        max_height: None,
        reveal: None,
        open_ms: None,
        name: String::new(),
        choice: None,
        passive: false,
    }
}

impl DeskMenu {
    /// The column of `DockAppMenu.qml`: sections, buttons and a ring for the keyboard.
    pub fn stack(mut self) -> Self {
        self.layout = MenuLayout::Stack;
        self
    }

    /// The menu is a choice among its rows and `row` (an index of [`items`](Self::items)) is the current one
    /// (`InputSourceSelector.qml`'s selection): the row is lit when the menu opens, the arrows start from it, and what the
    /// keyboard lights is drawn as the selection fill (the accent at 28 %) rather than the hover fill.
    pub fn choice(mut self, row: usize) -> Self {
        self.choice = Some(row);
        self
    }

    /// Rows 10 px from the sides and a tick after the label, not before it
    /// (`compactRows`, `TrayMenu.qml:224-225,260-265`): the desktop's, the dock's and the window
    /// menu.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// A card of exactly `width` px, as the dock's app menu is (280, or 320 with media or
    /// notifications). Without it the card is as wide as its widest label wants.
    pub fn fixed_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The size of the output the menu is on: a measured card takes at most 30 % of its width,
    /// a stack at most 80 % of its height, and none is wider or taller than the output less
    /// 8 px each side. A menu drawn inside its root (no popup backend) uses the root's size when
    /// this is not given; a popup is placed by the compositor, which knows the outputs, so
    /// without it only the limits that need no output apply.
    pub fn output(mut self, width: f32, height: f32) -> Self {
        self.output = Some((width, height));
        self
    }

    /// The tallest the card is before its rows scroll: 620 for a list, 80 % of the output for a
    /// stack.
    pub fn max_height(mut self, height: f32) -> Self {
        self.max_height = Some(height);
        self
    }

    /// Where the card scales in from, when it is not where [`DeskMenuAt::reveal`] says.
    pub fn reveal(mut self, origin: RevealOrigin) -> Self {
        self.reveal = Some(origin);
        self
    }

    /// How long the card takes to open: 160 ms, 80 for a menu of the dock's points and windows
    /// (`DockPointMenu.qml:18`).
    pub fn open_ms(mut self, ms: u64) -> Self {
        self.open_ms = Some(ms);
        self
    }

    /// The menu is only shown: it takes no keyboard and the window that had it keeps it
    /// (`keyboardInteractive: !root.cycling`, `InputSourceSelector.qml`). A popup of the menu that is already
    /// open keeps the keyboard it was opened with.
    pub fn passive(mut self) -> Self {
        self.passive = true;
        self
    }

    /// The accessible name of the menu.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The rows.
    pub fn items(&self) -> &[DeskMenuItem] {
        &self.items
    }

    /// The rows of the page entered through `path`: each index is a row of the page before it,
    /// and the row's submenu is the page.
    pub(crate) fn page(&self, path: &[usize]) -> &[DeskMenuItem] {
        let mut items: &[DeskMenuItem] = &self.items;
        for &index in path {
            match items.get(index).and_then(|row| row.submenu.as_deref()) {
                Some(sub) => items = sub,
                None => break,
            }
        }
        items
    }

    /// The height of one row of this menu.
    pub(crate) fn row_height_of(&self, row: &DeskMenuItem) -> f32 {
        self.row_height(row, section_height())
    }

    fn row_height(&self, row: &DeskMenuItem, label_height: f32) -> f32 {
        match (self.layout, row.kind) {
            (_, Kind::Action) => dim::ROW,
            (MenuLayout::List, Kind::Separator) => dim::SEPARATOR,
            (MenuLayout::Stack, Kind::Separator) => dim::STACK_SEPARATOR,
            (_, Kind::Section) => label_height + dim::SECTION_EXTRA,
            (_, Kind::Content) => row.content.as_ref().map_or(0.0, |(_, height)| *height),
        }
    }

    /// The height of the rows of `page`, with the space between them: the list's `contentHeight`.
    pub(crate) fn rows_height(&self, page: &[DeskMenuItem]) -> f32 {
        let label = section_height();
        let rows: f32 = page.iter().map(|row| self.row_height(row, label)).sum();
        rows + dim::GAP * page.len().saturating_sub(1) as f32
    }

    /// The width of the card showing `page` on an output `output` wide.
    pub(crate) fn card_width(&self, page: &[DeskMenuItem], output: f32) -> f32 {
        let room = if output > 0.0 {
            (output - 2.0 * dim::SCREEN_GAP).max(0.0)
        } else {
            f32::INFINITY
        };
        if let Some(width) = self.width {
            return width.min(room);
        }
        // `TrayMenu.qml:24-35`: the widest label, a check column, a gap, a tick, the card's
        // inset twice and a gap, kept between 220 and 30 % of the output.
        let widest = page
            .iter()
            .map(|row| text_width(&row.text(), DESK_TEXT))
            .fold(0.0_f32, f32::max);
        let limit = if output > 0.0 {
            (output * dim::WIDTH_SHARE).floor()
        } else {
            dim::WIDTH_LIMIT
        };
        let wanted =
            (widest + dim::CHECK_COLUMN + dim::INSET + dim::TICK + 2.0 * dim::INSET + dim::INSET)
                .ceil();
        wanted
            .max(dim::MIN_WIDTH)
            .min(limit.max(dim::MIN_WIDTH))
            .min(room)
    }

    /// The card's outer size when it shows the page entered through `path`, `fading` being the
    /// page it is sliding away from (the taller of the two sets the height,
    /// `TrayMenu.qml:37`), on an output of `output` (width, height; 0 when it is not known).
    pub fn card_size(
        &self,
        path: &[usize],
        fading: Option<&[usize]>,
        output: (f32, f32),
    ) -> (f32, f32) {
        let page = self.page(path);
        let width = self.card_width(page, output.0);
        let mut rows = self.rows_height(page);
        if let Some(from) = fading {
            rows = rows.max(self.rows_height(self.page(from)));
        }
        let cap = self.max_height.unwrap_or(match self.layout {
            MenuLayout::List => dim::MAX_HEIGHT,
            MenuLayout::Stack if output.1 > 0.0 => output.1 * 0.8,
            MenuLayout::Stack => dim::MAX_HEIGHT,
        });
        let back = if path.is_empty() {
            0.0
        } else {
            dim::BACK + dim::BACK_SPACE
        };
        let height = (rows + 2.0 * dim::INSET + back).min(cap);
        let room = if output.1 > 0.0 {
            (output.1 - 2.0 * dim::SCREEN_GAP).max(0.0)
        } else {
            f32::INFINITY
        };
        (width, height.min(room))
    }

    /// How the card of size `size` opens, closes and where it scales from, in `tokens` (reduced
    /// motion makes both 0) and opened at `at`.
    pub fn motion(&self, tokens: &Tokens, at: DeskMenuAt, size: (f32, f32)) -> MenuMotion {
        let origin = match self.reveal.unwrap_or_else(|| at.reveal()) {
            RevealOrigin::TopCentre => (size.0 / 2.0, 0.0),
            RevealOrigin::TopLeft => (0.0, 0.0),
            RevealOrigin::BottomCentre => (size.0 / 2.0, size.1),
        };
        let open = self.open_ms.unwrap_or(match at {
            DeskMenuAt::Point(_) => 80,
            _ => DeskMotion::PopupOpen.ms(),
        });
        MenuMotion {
            origin,
            from_scale: Desk::POPUP_INITIAL_SCALE,
            open_ms: tokens.motion(open),
            close_ms: DeskMotion::PopupClose.duration(tokens),
        }
    }
}

/// A section header's text height: the desktop's small text at its leading (`fontSmall` 12 px).
pub(crate) fn section_height() -> f32 {
    crate::style::desktop::DESK_SMALL.line()
}
