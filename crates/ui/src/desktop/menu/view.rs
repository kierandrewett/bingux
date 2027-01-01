//! The card and rows of a menu, drawn: `TrayMenu.qml:211-331` and `DockAppMenu.qml:270-480`.
//!
//! [`DeskMenuCard`] is the whole card. It reads the keyboard's place from a [`DeskNav`] state the
//! opener owns (the opener keeps the keyboard, and writes the state the card draws from), and
//! keeps what the pointer does to a row in the row: a row lights under the pointer in the root
//! that draws it, which in a popup is the popup's root.

use freya::prelude::*;

use super::nav::{DeskNav, PageChange, Stop};
use super::{DeskMenu, DeskMenuItem, DeskRowButton, Kind, MenuLayout, RowGlyph, dim};
use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::controls::{SpinnerSize, spinner};
use crate::desktop::{ChromeDraw, popup_card, symbolic_icon};
use crate::focus::ring_check::{Drawn, marker as focus_marker};
use crate::motion::{use_tween_curve, use_tween_with};
use crate::style::desktop::{DESK_CAPTION_STRONG, DESK_TEXT, DESK_TEXT_MEDIUM, qt_lighter};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::Ink;

/// The glyph of a checked row that is not compact: a text "✓" in the accent colour
/// (`TrayMenu.qml:248`).
const CHECK: &str = "\u{2713}";
/// The arrow of a row with a submenu (`TrayMenu.qml:267`).
const ARROW: &str = "\u{203a}";

/// What a row or button asks of the menu.
#[derive(Clone, PartialEq)]
pub(crate) struct Handlers {
    /// A row of the page now shown was pressed.
    pub(crate) on_row: EventHandler<usize>,
    /// A button of a row of the page now shown was pressed: `(row, button)`.
    pub(crate) on_button: EventHandler<(usize, usize)>,
    /// The Back button was pressed.
    pub(crate) on_back: EventHandler<()>,
    /// The page that was sliding has landed.
    pub(crate) on_landed: EventHandler<()>,
}

/// A menu's card: the popup card with the rows in it (and the Back button on a submenu's page).
/// Public for a host that draws a menu's card itself and for the taxonomy; [`Overlays::
/// show_desk_menu`](crate::shell::Overlays::show_desk_menu) is the way to open a menu.
#[derive(PartialEq)]
pub struct DeskMenuCard {
    menu: DeskMenu,
    nav: Option<State<DeskNav>>,
    size: Option<(f32, f32)>,
    draw: ChromeDraw,
    handlers: Option<Handlers>,
    start: Option<(Vec<usize>, Option<usize>)>,
    button: Option<usize>,
}

/// The card of `menu` with its own state: a row that has a submenu opens its page, Back and Left
/// come back, and an action does nothing. A menu that does something is opened through
/// [`Overlays::show_desk_menu`](crate::shell::Overlays::show_desk_menu).
pub fn desk_menu_card(menu: DeskMenu) -> DeskMenuCard {
    DeskMenuCard {
        menu,
        nav: None,
        size: None,
        draw: ChromeDraw::Tree,
        handlers: None,
        start: None,
        button: None,
    }
}

impl DeskMenuCard {
    /// Who draws the card's corners, edges and shadow: the tree by default.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// The card shows the page entered through `path` with the keyboard on row `row` of it:
    /// what a specimen of a submenu or of the keyboard highlight is.
    pub fn at(mut self, path: Vec<usize>, row: Option<usize>) -> Self {
        self.start = Some((path, row));
        self
    }

    /// The keyboard is on button `button` of the row [`at`](Self::at) names.
    pub fn button(mut self, button: usize) -> Self {
        self.button = Some(button);
        self
    }

    /// A card drawn from a state the opener keeps, at a size the opener worked out.
    pub(crate) fn driven(
        menu: DeskMenu,
        nav: State<DeskNav>,
        size: (f32, f32),
        draw: ChromeDraw,
        handlers: Handlers,
    ) -> Self {
        Self {
            menu,
            nav: Some(nav),
            size: Some(size),
            draw,
            handlers: Some(handlers),
            start: None,
            button: None,
        }
    }
}

impl Component for DeskMenuCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let start = self.start.clone();
        let button = self.button;
        let own = use_state(move || {
            let mut nav = DeskNav::default();
            if let Some((path, row)) = &start {
                nav.show(path.clone(), row.map(|row| Stop { row, button }));
            }
            nav
        });
        let nav = self.nav.unwrap_or(own);
        let menu = self.menu.clone();
        let own_handlers = Handlers {
            on_row: EventHandler::new({
                let menu = menu.clone();
                move |row: usize| {
                    let mut nav = nav;
                    nav.write().pointer_activate();
                    nav.write().enter(&menu, row);
                }
            }),
            on_button: EventHandler::new(|_: (usize, usize)| {}),
            on_back: EventHandler::new(move |_: ()| {
                let mut nav = nav;
                nav.write().back();
            }),
            on_landed: EventHandler::new(move |_: ()| {
                let mut nav = nav;
                nav.write().finish_page();
            }),
        };
        let handlers = self.handlers.clone().unwrap_or(own_handlers);
        let state = nav.read().clone();
        let window = crate::surface::window_size();
        let output = (window.width, window.height);
        let size = self.size.unwrap_or_else(|| {
            menu.card_size(
                state.path(),
                state.change().map(|change| change.from.as_slice()),
                output,
            )
        });
        let inner = (size.0 - 2.0 * dim::INSET, size.1 - 2.0 * dim::INSET);
        let back = !state.path().is_empty();
        let viewport = inner.1
            - if back {
                dim::BACK + dim::BACK_SPACE
            } else {
                0.0
            };
        let body = rect()
            .width(Size::px(inner.0))
            .height(Size::px(inner.1))
            .tw(&tokens, &[flex_col()])
            .maybe_child(back.then(|| {
                Element::from(BackButton {
                    on_press: handlers.on_back.clone(),
                    enabled: state.change().is_none(),
                })
            }))
            .child(match state.change() {
                Some(change) => Element::from(PageSlide {
                    menu: menu.clone(),
                    change: change.clone(),
                    to: state.path().to_vec(),
                    size: (inner.0, viewport),
                    handlers: handlers.clone(),
                }),
                None => Element::from(PageView {
                    menu: menu.clone(),
                    path: state.path().to_vec(),
                    size: (inner.0, viewport),
                    sliding: false,
                    highlighted: state.highlighted().filter(|_| state.keyboard()),
                    handlers: handlers.clone(),
                }),
            });
        rect()
            .component("DeskMenu")
            .a11y_role(AccessibilityRole::Menu)
            .a11y_alt(menu.name.clone())
            .child(
                popup_card(body)
                    .width_px(size.0)
                    .inset(Space::new(dim::INSET, dim::INSET))
                    .draw(self.draw),
            )
    }
}

/// The Back button of a submenu's page: an `ActionButton` 36 px high over the whole width, its
/// resting fill the elevated one, 4 px above the list (`TrayMenu.qml:273-282`).
#[derive(PartialEq)]
struct BackButton {
    on_press: EventHandler<()>,
    enabled: bool,
}

impl Component for BackButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let on_press = self.on_press.clone();
        let fill_colour = if self.enabled && pressing() {
            DeskPaint::Pressed
        } else if self.enabled && hovering() {
            DeskPaint::Hover
        } else {
            DeskPaint::Elevated
        }
        .color(&tokens);
        rect()
            .component("DeskMenuBack")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt("Back")
            .height(Size::px(dim::BACK))
            .tw(
                &tokens,
                &[
                    w_full(),
                    mb(S1),
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Center),
                    rounded(Radius::Control),
                    fill(fill_colour),
                ],
            )
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                pressing.set(false);
                if press.tap(&event) {
                    on_press.call(());
                }
            })
            .child(
                DESK_TEXT
                    .label(&tokens, crate::tr!("ui-nav-back"))
                    .max_lines(1),
            )
    }
}

/// A page sliding: the page the card leaves goes out one way while fading, the page it comes to
/// comes in from the other (`TrayMenu.qml:288-305`), 160 ms along out cubic.
#[derive(PartialEq)]
struct PageSlide {
    menu: DeskMenu,
    change: PageChange,
    to: Vec<usize>,
    size: (f32, f32),
    handlers: Handlers,
}

impl Component for PageSlide {
    fn render_key(&self) -> DiffKey {
        // A new change is a new slide: the clock starts again from 0.
        DiffKey::U64(self.change.generation)
    }

    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ms = DeskMotion::PageSlide.duration(&tokens);
        let progress = use_tween_with(0.0, 1.0, ms, Curve::OutCubic.function());
        let landed = self.handlers.on_landed.clone();
        use_side_effect_with_deps(&(progress >= 1.0), move |&done: &bool| {
            if done {
                landed.call(());
            }
        });
        let width = self.size.0;
        let direction = f32::from(self.change.direction);
        let page = |path: &[usize], offset: f32, opacity: f32| {
            rect()
                .position(Position::new_absolute().top(0.0).left(0.0))
                .width(Size::px(width))
                .height(Size::px(self.size.1))
                .offset_x(offset)
                .opacity(opacity)
                .child(PageView {
                    menu: self.menu.clone(),
                    path: path.to_vec(),
                    size: self.size,
                    sliding: true,
                    highlighted: None,
                    handlers: self.handlers.clone(),
                })
        };
        rect()
            .component("DeskMenuSlide")
            .width(Size::px(width))
            .height(Size::px(self.size.1))
            .tw(&tokens, &[clip()])
            .child(page(
                &self.change.from,
                -direction * progress * width,
                1.0 - progress,
            ))
            .child(page(
                &self.to,
                direction * (1.0 - progress) * width,
                progress,
            ))
    }
}

/// The rows of one page, scrolled when they are taller than the card.
#[derive(PartialEq)]
struct PageView {
    menu: DeskMenu,
    path: Vec<usize>,
    size: (f32, f32),
    /// The rows are disabled: the page is part of a slide.
    sliding: bool,
    highlighted: Option<Stop>,
    handlers: Handlers,
}

impl Component for PageView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let page = self.menu.page(&self.path);
        let total = self.menu.rows_height(page);
        let scroll = use_scroll_controller(ScrollConfig::default);
        let seek = scroll;
        let viewport = self.size.1;
        // The row the keyboard reached stays in view (`positionViewAtIndex(ListView.Contain)`).
        let lit_row = self.highlighted.map(|stop| stop.row);
        let heights: Vec<f32> = page
            .iter()
            .map(|row| self.menu.row_height_of(row))
            .collect();
        let scroll_heights = heights.clone();
        use_side_effect_with_deps(&lit_row, move |&row: &Option<usize>| {
            let Some(row) = row else { return };
            let top: f32 = scroll_heights.iter().take(row).map(|h| h + dim::GAP).sum();
            let bottom = top + scroll_heights.get(row).copied().unwrap_or(0.0);
            let mut scroll = seek;
            // The offset is read without listening, so a wheel turn does not run the effect again and snap the page to the lit row.
            let shown = -(scroll.offset().1 as f32);
            let want = if top < shown {
                top
            } else if bottom > shown + viewport {
                bottom - viewport
            } else {
                return;
            };
            scroll.scroll_to_y(-(want.max(0.0) as i32));
        });
        // A choice's selection fill is one rectangle under the rows that slides to the row the keyboard reaches
        // (`InputSourceSelector.qml:328-334`, `Behavior on y`: `Theme.motion`, out cubic). It is enabled once the card has
        // finished opening (`inputMenu.revealScale === 1`), so the first place it takes does not slide.
        let slides = self.menu.choice.is_some() && self.menu.layout != MenuLayout::Stack;
        let revealed = use_tween_with(
            0.0,
            1.0,
            DeskMotion::PopupOpen.duration(&tokens),
            Curve::OutCubic.function(),
        ) >= 1.0;
        let lit_place = lit_row.filter(|_| slides).map(|row| {
            let top: f32 = heights.iter().take(row).map(|h| h + dim::GAP).sum();
            (top, heights.get(row).copied().unwrap_or(0.0))
        });
        let selection_y = use_tween_curve(
            lit_place.map_or(0.0, |(top, _)| top),
            if revealed {
                DeskMotion::Quick.duration(&tokens)
            } else {
                0
            },
            Curve::OutCubic,
        );
        let rows = rect()
            .width(Size::fill())
            .tw(&tokens, &[flex_col(), gap(Space::new(dim::GAP, dim::GAP))])
            .maybe_child(lit_place.filter(|_| !self.sliding).map(|(_, height)| {
                rect()
                    .component("DeskMenuSelection")
                    .interactive(false)
                    .position(Position::new_absolute().top(selection_y).left(0.0))
                    .width(Size::fill())
                    .height(Size::px(height))
                    .tw(
                        &tokens,
                        &[
                            rounded(Radius::Control),
                            fill(DeskPaint::Selection.color(&tokens)),
                        ],
                    )
            }))
            .children(page.iter().enumerate().map(|(index, item)| {
                Element::from(RowView {
                    item: item.clone(),
                    index,
                    layout: self.menu.layout,
                    compact: self.menu.compact,
                    choice: self.menu.choice.is_some(),
                    enabled: !self.sliding,
                    lit: self.highlighted.filter(|stop| stop.row == index),
                    handlers: self.handlers.clone(),
                })
            }));
        let view = rect()
            .width(Size::fill())
            .height(Size::px(viewport))
            .tw(&tokens, &[clip()]);
        if total > viewport + 0.5 {
            view.child(ScrollView::new_controlled(scroll).child(rows))
        } else {
            view.child(rows)
        }
    }
}

/// One row of a menu.
#[derive(PartialEq)]
struct RowView {
    item: DeskMenuItem,
    index: usize,
    layout: MenuLayout,
    compact: bool,
    /// The menu is a choice ([`DeskMenu::choice`]): the keyboard's row is lit with the selection fill.
    choice: bool,
    /// The page is not sliding: the row answers the pointer.
    enabled: bool,
    /// Where the keyboard is on this row.
    lit: Option<Stop>,
    handlers: Handlers,
}

impl Component for RowView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let item = &self.item;
        let stack = self.layout == MenuLayout::Stack;
        match item.kind {
            Kind::Separator => {
                // `TrayMenu.qml:235-240`: a 1 px line 12 px shorter than the row; the stack's is
                // 12 px in from each side at 0.8 opacity (`DockAppMenu.qml:466-480`).
                let (height, inset, opacity) = if stack {
                    (dim::STACK_SEPARATOR, dim::SPACE_PAD, 0.8)
                } else {
                    (dim::SEPARATOR, dim::SPACE_SEPARATOR, 1.0)
                };
                return rect()
                    .component("DeskMenuSeparator")
                    .height(Size::px(height))
                    .tw(
                        &tokens,
                        &[w_full(), px(inset), flex_col(), justify(Align::Center)],
                    )
                    .child(rect().opacity(opacity).tw(
                        &tokens,
                        &[
                            w_full(),
                            h(Dim::Hairline),
                            bg(Paint::Desk(DeskPaint::Outline)),
                        ],
                    ))
                    .into_element();
            }
            Kind::Section => {
                // A muted 12 px DemiBold line at the bottom of its row, 12 px in from each side.
                return rect()
                    .component("DeskMenuSection")
                    .height(Size::px(super::section_height() + dim::SECTION_EXTRA))
                    .tw(
                        &tokens,
                        &[
                            w_full(),
                            px(dim::SPACE_PAD),
                            flex_col(),
                            justify(Align::End),
                        ],
                    )
                    .a11y_role(AccessibilityRole::Heading)
                    .a11y_alt(item.label.clone())
                    .child(
                        DESK_CAPTION_STRONG
                            .label(&tokens, item.label.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .into_element();
            }
            Kind::Content => {
                let (content, height) = item.content.clone().expect("content row has content");
                return rect()
                    .height(Size::px(height))
                    .tw(&tokens, &[w_full()])
                    .child(content)
                    .into_element();
            }
            Kind::Action => {}
        }

        let live = self.enabled && item.enabled;
        let lit_row = self.lit.is_some_and(|stop| stop.button.is_none());
        // The list lights the keyboard's row as the pointer does (`TrayMenu.qml:233`); the stack
        // draws a ring (`ActionButton.qml:37`).
        // A choice's lit row is the selection fill with the pointer's fill laid over it (`InputSourceSelector.qml`: the
        // selection rectangle sits under the rows, whose own fills are the pointer's).
        let pointer_fill = if live && pressing() {
            Some(DeskPaint::Pressed)
        } else if live && (hovering() || (!stack && lit_row && !self.choice)) {
            Some(DeskPaint::Hover)
        } else {
            None
        };
        let row_fill = pointer_fill.map_or_else(
            || Paint::Transparent.color(&tokens),
            |paint| paint.color(&tokens),
        );
        let accent = Paint::Accent.color(&tokens);
        let ink = if item.selected {
            accent
        } else if item.loading || (!stack && !item.enabled) {
            DeskPaint::Muted.color(&tokens)
        } else {
            DeskPaint::Text.color(&tokens)
        };
        let label = {
            let style = if item.selected {
                DESK_TEXT_MEDIUM
            } else {
                DESK_TEXT
            };
            rect()
                .width(Size::flex(1.0))
                .child(
                    style
                        .label_filled(&tokens, item.text(), ink)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .into_element()
        };
        let mut parts: Vec<Element> = Vec::new();
        let pad_left = if self.compact {
            dim::SPACE_COMPACT
        } else {
            dim::SPACE_PAD
        };
        let pad_right = if stack && !item.buttons.is_empty() {
            // `DockAppMenu.qml:291`: a row with buttons gives them 4 px of the edge.
            S1
        } else if self.compact {
            dim::SPACE_COMPACT
        } else {
            dim::SPACE_PAD
        };
        if stack {
            if item.loading {
                parts.push(
                    spinner(SpinnerSize::Small)
                        .ink(Paint::Accent)
                        .into_element(),
                );
            } else if let Some(icon) = &item.icon {
                parts.push(
                    crate::app_icon::app_icon(icon.clone(), IconSize::Control).into_element(),
                );
            }
        } else if !self.compact {
            // The check column is always there, whether or not the row is ticked.
            parts.push(
                rect()
                    .width(Size::px(dim::CHECK_COLUMN))
                    .child(
                        DESK_TEXT
                            .label_filled(&tokens, if item.checked { CHECK } else { "" }, accent)
                            .max_lines(1),
                    )
                    .into_element(),
            );
        }
        parts.push(label);
        if !stack && self.compact && item.checked {
            parts.push(
                symbolic_icon("object-select-symbolic")
                    .size(IconSize::Text)
                    .colour(accent)
                    .into_element(),
            );
        }
        if !stack && item.submenu.is_some() {
            parts.push(
                DESK_TEXT
                    .in_ink(Ink::Desk(DeskPaint::Muted))
                    .label(&tokens, ARROW)
                    .max_lines(1)
                    .into_element(),
            );
        }
        for (number, button) in item.buttons.iter().enumerate() {
            let lit = self.lit.is_some_and(|stop| stop.button == Some(number));
            parts.push(
                RowButtonView {
                    button: button.clone(),
                    lit,
                    row: self.index,
                    number,
                    enabled: self.enabled,
                    on_button: self.handlers.on_button.clone(),
                }
                .into_element(),
            );
        }

        let on_row = self.handlers.on_row.clone();
        let index = self.index;
        let ringed = stack && live && lit_row;
        // A list row's keyboard light is its fill, whether or not the pointer is also on it.
        let shaded = !stack && live && lit_row;
        let mut row = rect()
            .component("DeskMenuRow")
            .a11y_role(AccessibilityRole::MenuItem)
            .a11y_alt(item.text())
            .a11y_enabled(item.enabled)
            .a11y_builder({
                let checked = item.checked;
                let sub = item.submenu.is_some();
                move |node| {
                    if sub {
                        node.set_has_popup(accesskit::HasPopup::Menu);
                    }
                    if checked {
                        node.set_role(AccessibilityRole::MenuItemCheckBox);
                        node.set_toggled(accesskit::Toggled::True);
                    }
                }
            })
            .height(Size::px(dim::ROW))
            .tw(
                &tokens,
                &[
                    w_full(),
                    pl(pad_left),
                    pr(pad_right),
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(S2),
                    rounded(Radius::Control),
                    fill(row_fill),
                ],
            )
            .maybe(ringed, |row| {
                row.tw(&tokens, &[border(Line::Ring(Paint::Accent))])
                    .child(focus_marker(Drawn::Border))
            })
            .maybe(shaded, |row| row.child(focus_marker(Drawn::Fill)));
        if live {
            // Over and out, not enter and leave: those belong to the deepest element that
            // listens, so the pointer on a button of the row would take the row's light away,
            // where the QML's row stays lit under its buttons.
            row = row
                .on_pointer_over(move |_| hovering.set(true))
                .on_pointer_out(move |_| {
                    hovering.set(false);
                    pressing.set_if_modified(false);
                })
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    event.stop_propagation();
                    pressing.set(true);
                    press.begin(&event, None);
                })
                .on_press(move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    pressing.set(false);
                    if press.tap(&event) {
                        on_row.call(index);
                    }
                });
        }
        row.children(parts).into_element()
    }
}

/// A button at the end of a stack's row (`DockAppMenu.qml:325-408`): 28 px square, an 8 px
/// corner, lit by the pressed fill under the pointer and by `lighter(pressed, 1.2)` while down,
/// the accent ring for the keyboard.
#[derive(PartialEq)]
struct RowButtonView {
    button: DeskRowButton,
    lit: bool,
    row: usize,
    number: usize,
    enabled: bool,
    on_button: EventHandler<(usize, usize)>,
}

impl Component for RowButtonView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let (row, number) = (self.row, self.number);
        let on_button = self.on_button.clone();
        let live = self.enabled;
        let pressed = DeskPaint::Pressed.color(&tokens);
        let button_fill = if live && pressing() {
            qt_lighter(pressed, 1.2)
        } else if live && hovering() {
            pressed
        } else {
            Paint::Transparent.color(&tokens)
        };
        let glyph: Element = if self.button.busy {
            spinner(SpinnerSize::Medium)
                .ink(Paint::Desk(DeskPaint::Text))
                .into_element()
        } else {
            let (text, size) = match self.button.glyph {
                RowGlyph::More => ("\u{22ef}", 16.0),
                RowGlyph::Close => ("\u{00d7}", 22.0),
            };
            let glyph = DESK_TEXT.label(&tokens, text);
            // ui-lint: allow(the QML's glyphs are 16 and 22 px: no step of the type ramp)
            glyph.font_size(size).max_lines(1).into_element()
        };
        rect()
            .component("DeskMenuRowButton")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.button.name.clone())
            .a11y_enabled(live)
            .width(Size::px(dim::BUTTON))
            .height(Size::px(dim::BUTTON))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Center),
                    // The card's radius less the 12 px of an `ActionButton`'s padding: 8.
                    rounded(Radius::Inner),
                    fill(button_fill),
                ],
            )
            .maybe(self.lit && live, |button| {
                button
                    .tw(&tokens, &[border(Line::Ring(Paint::Accent))])
                    .child(focus_marker(Drawn::Border))
            })
            .maybe(live, |button| {
                button
                    .on_pointer_enter(move |_| hovering.set(true))
                    .on_pointer_leave(move |_| {
                        hovering.set(false);
                        pressing.set_if_modified(false);
                    })
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        // The row under the button is hovered already: the button's press is its own.
                        event.stop_propagation();
                        pressing.set(true);
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        pressing.set(false);
                        on_button.call((row, number));
                    })
            })
            .child(glyph)
    }
}
