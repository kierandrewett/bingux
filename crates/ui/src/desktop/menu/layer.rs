//! The opener's half of a menu: what the root that opened it keeps (the shield that closes it,
//! the keyboard, the state the card is drawn from) and how the card gets onto the screen.
//!
//! The route is the one every bingux-ui menu takes ([`crate::shell::panel`]): with a popup
//! backend installed on the root (the host's `EmbedPopups`) the card is drawn by a second root in
//! a surface of the backend's making, and this layer holds only the clear shield, the focus node
//! and the key handler: the keys the compositor gives the popup are sent to the root that opened
//! it. Without a backend the card is drawn inside the root, scaled in about its origin.

use std::time::Duration;

use freya::prelude::*;

use super::nav::{MenuKey, Outcome};
use super::view::{DeskMenuCard, Handlers};
use super::{DeskMenu, DeskMenuAt, Kind, MenuLayout};
use crate::desktop::ChromeDraw;
use crate::focus::use_focus_core;
use crate::motion::{use_tween_curve, use_tween_with};
use crate::nav::ModalKind;
use crate::nav::router::use_modal;
use crate::popup_windows::backend::Parent;
use crate::popup_windows::place::resolve;
use crate::popup_windows::portal::{Want, use_native_popup};
use crate::shell::overlays::Overlays;
use crate::shell::panel::{PanelRect, passive_shield, shield};
use crate::style::*;
use crate::surface::use_tokens;

/// An open menu and where it opened.
#[derive(Clone, PartialEq)]
pub(crate) struct DeskMenuOpen {
    pub(crate) at: DeskMenuAt,
    pub(crate) menu: DeskMenu,
}

/// The menu key an event is, if any. Escape is the shield's: it hears it anywhere in the root.
fn menu_key(event: &Event<KeyboardEventData>) -> Option<MenuKey> {
    let modifiers = event.modifiers;
    if modifiers.contains(Modifiers::CONTROL)
        || modifiers.contains(Modifiers::ALT)
        || modifiers.contains(Modifiers::META)
    {
        return None;
    }
    match &event.key {
        Key::Named(NamedKey::ArrowDown) => Some(MenuKey::Down),
        Key::Named(NamedKey::ArrowUp) => Some(MenuKey::Up),
        Key::Named(NamedKey::ArrowLeft) => Some(MenuKey::Left),
        Key::Named(NamedKey::ArrowRight) => Some(MenuKey::Right),
        Key::Named(NamedKey::Enter) => Some(MenuKey::Enter),
        Key::Character(text) if text == " " => Some(MenuKey::Enter),
        Key::Named(NamedKey::Tab) if modifiers.contains(Modifiers::SHIFT) => {
            Some(MenuKey::ShiftTab)
        }
        Key::Named(NamedKey::Tab) => Some(MenuKey::Tab),
        _ => None,
    }
}

/// A page change that takes no time under reduced motion lands at once. `slide_ms` is read where
/// the layer renders: a handler of a popup's root has no tokens of its own to ask.
fn settle_page(mut overlays: Overlays, slide_ms: u64) {
    if slide_ms == 0 {
        overlays.desk_nav.write().finish_page();
    }
}

/// The action of the row at the end of `path`.
fn press_row(menu: &DeskMenu, path: &[usize]) -> Option<EventHandler<()>> {
    let (last, parents) = path.split_last()?;
    let row = menu.page(parents).get(*last)?;
    (row.kind == Kind::Action && row.enabled).then(|| row.on_press.clone())
}

/// A press of row `row` of the page shown: a submenu opens its page, an action closes the menu
/// and runs.
fn row_pressed(mut overlays: Overlays, menu: &DeskMenu, row: usize, slide_ms: u64) {
    let path = overlays.desk_nav.peek().path().to_vec();
    overlays.desk_nav.write().pointer_activate();
    let Some(item) = menu.page(&path).get(row) else {
        return;
    };
    if !item.enabled {
        return;
    }
    if item.submenu.is_some() {
        overlays.desk_nav.write().enter(menu, row);
        settle_page(overlays, slide_ms);
        return;
    }
    let press = item.on_press.clone();
    // Close first, so the action can open a menu of its own.
    overlays.close_desk_menu();
    press.call(());
}

/// A key pressed while the menu is open.
fn key_pressed(
    mut overlays: Overlays,
    menu: &DeskMenu,
    slide_ms: u64,
    event: Event<KeyboardEventData>,
) {
    Platform::get()
        .current_window()
        .navigation_mode
        .set(NavigationMode::Keyboard);
    let Some(key) = menu_key(&event) else {
        return;
    };
    let outcome = overlays.desk_nav.write().key(menu, key);
    settle_page(overlays, slide_ms);
    match outcome {
        Outcome::Ignored => {}
        Outcome::Handled => event.stop_propagation(),
        Outcome::Close => {
            event.stop_propagation();
            overlays.close_desk_menu();
        }
        Outcome::Activate(path) => {
            event.stop_propagation();
            let press = press_row(menu, &path);
            overlays.close_desk_menu();
            if let Some(press) = press {
                press.call(());
            }
        }
        Outcome::Button { row, button } => {
            event.stop_propagation();
            let path = overlays.desk_nav.peek().path().to_vec();
            if let Some(button) = menu
                .page(&path)
                .get(row)
                .and_then(|item| item.buttons.get(button))
            {
                button.on_press.call(());
            }
        }
    }
}

/// The menu being open, as the overlays draw it.
#[derive(Clone, PartialEq)]
pub(crate) struct DeskMenuLayer {
    pub(crate) overlays: Overlays,
    pub(crate) open: DeskMenuOpen,
    pub(crate) closing: bool,
    pub(crate) layer: Layer,
}

impl Component for DeskMenuLayer {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let core = use_focus_core();
        let overlays = self.overlays;
        let closing = self.closing;
        let focus = overlays.desk_panel;
        let popup = use_native_popup();
        // The rows and buttons of this menu may show a tip over it.
        use_provide_context(|| crate::controls::tooltip::InsideMenu);
        let passive = self.open.menu.passive;
        use_side_effect(move || {
            if !closing && !passive {
                focus.request_focus();
            }
        });
        let dismiss = EventHandler::new(move |_: ()| overlays.close_desk_menu());
        // Back (Alt+Left, the mouse's Back button) closes a menu as Escape does.
        use_modal(
            !closing,
            ModalKind::Menu,
            &self.open.menu.name,
            dismiss.clone(),
        );

        let menu = self.open.menu.clone();
        let at = self.open.at;
        let nav = overlays.desk_nav.read().clone();
        let root = crate::surface::window_size();
        let backend = crate::popup_windows::backend();
        // A popup is placed by the compositor, which knows the outputs: the root's own size says
        // nothing about them, so only what the menu was told counts.
        let output = menu.output.unwrap_or(if backend.is_some() {
            (0.0, 0.0)
        } else {
            (root.width, root.height)
        });
        let size = menu.card_size(
            nav.path(),
            nav.change().map(|change| change.from.as_slice()),
            output,
        );
        let motion = menu.motion(&tokens, at, size);
        // A stack (the dock's app menu) follows its rows over 240 ms as they come and go, along both sides, the card keeping
        // the edge it hangs from (`DockAppMenu.qml:55-67`); a list's page change is not animated.
        let resize_ms = if menu.layout == MenuLayout::Stack {
            DeskMotion::MenuResize.duration(&tokens)
        } else {
            0
        };
        let size = (
            use_tween_curve(size.0, resize_ms, DeskMotion::MenuResize.curve()),
            use_tween_curve(size.1, resize_ms, DeskMotion::MenuResize.curve()),
        );
        let slide_ms = DeskMotion::PageSlide.duration(&tokens);

        // The pointer's half of the card: a press on a row or a button.
        let handlers = Handlers {
            on_row: EventHandler::new({
                let menu = menu.clone();
                move |row: usize| row_pressed(overlays, &menu, row, slide_ms)
            }),
            on_button: EventHandler::new({
                let menu = menu.clone();
                move |(row, button): (usize, usize)| {
                    let mut overlays = overlays;
                    overlays.desk_nav.write().pointer_activate();
                    let path = overlays.desk_nav.peek().path().to_vec();
                    if let Some(button) = menu
                        .page(&path)
                        .get(row)
                        .and_then(|item| item.buttons.get(button))
                    {
                        button.on_press.call(());
                    }
                }
            }),
            on_back: EventHandler::new(move |_: ()| {
                let mut overlays = overlays;
                overlays.desk_nav.write().pointer_activate();
                overlays.desk_nav.write().back();
                settle_page(overlays, slide_ms);
            }),
            on_landed: EventHandler::new(move |_: ()| {
                let mut overlays = overlays;
                overlays.desk_nav.write().finish_page();
            }),
        };

        // How far the card the root draws itself is revealed: the same clock whichever way.
        let shown = use_tween_with(
            0.0,
            if closing { 0.0 } else { 1.0 },
            if closing {
                motion.close_ms
            } else {
                motion.open_ms
            },
            Curve::OutCubic.function(),
        );

        // Once the exit has played, the menu is gone.
        let close_ms = motion.close_ms;
        use_side_effect_with_deps(&closing, move |&closing: &bool| {
            if !closing {
                return;
            }
            spawn(async move {
                timer(Duration::from_millis(close_ms)).await;
                overlays.finish_desk_menu();
            });
        });

        let escape = dismiss.clone();
        let keys = menu.clone();
        let key_handler = EventHandler::new(move |event: Event<KeyboardEventData>| {
            key_pressed(overlays, &keys, slide_ms, event);
        });

        if let Some(backend) = backend {
            // The popup draws the card; this root keeps the shield, the focus and the keys.
            let gutter = backend.gutter();
            let draw = if gutter == 0.0 {
                ChromeDraw::Host
            } else {
                ChromeDraw::Tree
            };
            let card = DeskMenuCard::driven(menu.clone(), overlays.desk_nav, size, draw, handlers);
            let content = rect()
                .expanded()
                .child(
                    rect()
                        .position(Position::new_global().top(gutter).left(gutter))
                        .child(card),
                )
                .into_element();
            popup.sync(
                &backend,
                Want {
                    open: !closing,
                    placement: at.request(size).revealed(motion.reveal(size)),
                    parent: Parent::Window(u64::from(crate::host::window_id())),
                    origin: (0.0, 0.0),
                    on_dismiss: dismiss.clone(),
                    content,
                    keyboard: !menu.passive,
                },
            );
            if closing {
                // A menu that has started to close takes no input: the next press goes to what is under it.
                return passive_shield(&tokens).layer(self.layer).into_element();
            }
            return shield(&tokens, core, dismiss, escape)
                .layer(self.layer)
                .a11y_id(focus)
                .a11y_focusable(true)
                .on_key_down(move |event: Event<KeyboardEventData>| key_handler.call(event))
                .into_element();
        }

        // No backend: the card is drawn here, placed as the compositor would and scaled in about
        // its origin.
        let window = PanelRect {
            x: 0.0,
            y: 0.0,
            width: root.width,
            height: root.height,
        };
        let placed = resolve(&at.request(size), (0.0, 0.0), window);
        // The card opens from 0.9; closing it only fades it (`ShellPopup.qml:158-169`).
        let scale = if closing {
            1.0
        } else {
            motion.from_scale + (1.0 - motion.from_scale) * shown
        };
        let card = DeskMenuCard::driven(menu, overlays.desk_nav, size, ChromeDraw::Tree, handlers);
        let surface = rect()
            .position(Position::new_global().top(placed.y).left(placed.x))
            .layer(crate::layers::PANEL)
            .width(Size::px(size.0))
            .opacity(shown)
            .scale(scale)
            .transform_origin((
                motion.origin.0 / size.0.max(1.0),
                motion.origin.1 / size.1.max(1.0),
            ))
            .a11y_id(focus)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Menu)
            // A press inside the card never reaches the shield.
            .on_pointer_down(|event: Event<PointerEventData>| event.stop_propagation())
            .on_wheel(|event: Event<WheelEventData>| event.stop_propagation())
            .on_key_down(move |event: Event<KeyboardEventData>| key_handler.call(event))
            .child(card);
        let backdrop = if closing {
            passive_shield(&tokens)
        } else {
            shield(&tokens, core, dismiss, escape)
        };
        backdrop.layer(self.layer).child(surface).into_element()
    }
}
