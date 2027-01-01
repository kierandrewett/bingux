//! The bare desktop: the surface that hears a right click and opens the desktop menu.
//!
//! The surface draws nothing. It is a click catcher over the whole output at the background band (its picture is one transparent
//! pixel stretched over it), under every window and bar, so it hears only the clicks that land on empty desktop. It is there
//! whether or not a picture is set, which is what lets the menu open over the compositor's own background.
//!
//! A right press opens the menu where the pointer is. The menu is the shell's menu component (`bingux_ui::desktop::desk_menu`, in
//! its list layout, with compact rows as `DesktopMenu.qml` has): a small root asks for it with `Overlays::show_desk_menu`, and the
//! popup backend of the host draws the card as a node of its own over an outside-click catcher. The component places the card (its
//! corner at the pointer, slid in from an edge that is too near and never flipped, clear of the bar and the dock's room) and owns
//! the keys, so the host adds no placement policy of its own.
//!
//! Each right click toggles the menu. A right click while the menu is up lands on the catcher, whose release closes it; the next
//! one reaches the desktop from the turn that starts the card's fade, while the card still fades out, and opens the menu again.
//! A right press that reaches the desktop while the menu is still being opened closes it. The root that asks for the menu is made
//! at the first right press and kept for the output's life, so its menu's card is kept between opens too and the second open draws
//! nothing new.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::desktop::MenuAsk;
use bingux_shell_host::embed::{EmbedContent, EmbedPopups, menu_look, menu_tokens};
use bingux_shell_host::panels::Dismissal;
use bingux_shell_host::{Attach, Caps, Content, Curve, Damage, Frame, Input, PopupMotion, Waker};
use bingux_ui::access::{self, Access};
use bingux_ui::desktop::{DeskMenuAt, PopupChrome, desk_menu, desk_menu_item};
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, rect,
};
use bingux_ui::embed::{Appearance, PointerButton};
use bingux_ui::prelude::use_overlays;
use bingux_ui::style::Desk;

use crate::menu::{Entry, Launcher, dispatch};

/// How the menu's card moves on one renderer, and what the roots that draw it are told.
#[derive(Clone, Debug, PartialEq)]
pub struct CardStyle {
    /// How the card appears and goes: it fades in over 160 ms and out over 120 ms, both along out cubic (`Theme.popupOpenMotion`,
    /// `Theme.popupCloseMotion`). None when motion is off.
    pub motion: Option<PopupMotion>,
    /// The scale the card opens at and grows from along `motion`, about the middle of its top edge (`Theme.popupOpenScale`,
    /// `ShellPopup.qml:97-98,121-129`). None when motion is off, since the zoom plays with the fade.
    pub zoom_from: Option<f64>,
    /// The renderer has no `program` effects, so no blur: the card and its rows take the flat palette (opaque, `Theme.flatSurfaces`)
    /// and every motion is off, as the QML does under software rendering (`Theme.qml:82,233`).
    pub flat: bool,
    /// The appearance the roots are made with: with motion off when the compositor, the environment or a flat renderer says so.
    pub appearance: Appearance,
}

/// The style of the card on a renderer with `caps`, for `appearance`.
///
/// The card fades and grows from 0.9 (`ShellPopup.qml:97-98,121-129`). A menu grows about the point the toolkit names for it (its
/// corner at the pointer); any other card, about the middle of the edge it hangs from.
pub fn card_style(appearance: &Appearance, caps: &Caps) -> CardStyle {
    let flat = !caps.program;
    let mut appearance = appearance.clone();
    appearance.reduced_motion |= caps.reduced_motion || flat;
    let chrome = PopupChrome::of(&menu_tokens(&appearance, caps));
    let motion = (chrome.open_ms > 0 || chrome.close_ms > 0).then(|| PopupMotion {
        seconds: chrome.open_ms as f64 / 1000.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((chrome.close_ms as f64 / 1000.0, Curve::OutCubic)),
    });
    CardStyle {
        zoom_from: motion.map(|_| f64::from(Desk::POPUP_INITIAL_SCALE)),
        motion,
        flat,
        appearance,
    }
}

/// The root that opens the menu: a press anywhere on it shows the entries at the place the content left in `at`, on an output of
/// the size in `output` (logical pixels; both are read at the press). A menu that is still fading out lets the press through
/// (its shield takes no input once it closes) and is shown again at once, at the new place.
#[derive(Clone)]
struct OpenMenu {
    at: Rc<Cell<(f32, f32)>>,
    output: Rc<Cell<(f32, f32)>>,
    entries: Rc<Vec<Entry>>,
    launcher: Rc<dyn Launcher>,
}

impl PartialEq for OpenMenu {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.at, &other.at)
    }
}

impl Component for OpenMenu {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        let (at, output, entries, launcher) = (
            Rc::clone(&self.at),
            Rc::clone(&self.output),
            Rc::clone(&self.entries),
            Rc::clone(&self.launcher),
        );
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                let items = entries
                    .iter()
                    .map(|entry| {
                        let (entry, launcher) = (entry.clone(), Rc::clone(&launcher));
                        desk_menu_item(entry.label, move |()| {
                            dispatch(&entry, &*launcher);
                        })
                    })
                    .collect();
                let (width, height) = output.get();
                let menu = desk_menu(items)
                    .compact()
                    .output(width, height)
                    .name("Desktop menu");
                overlays.show_desk_menu(DeskMenuAt::Desktop(at.get()), menu);
            })
    }
}

/// The root's size in logical pixels: it only has to take one press, so it is as small as it can be.
const ROOT_SIZE: f32 = 8.0;

/// The root that asks for the menu, with where the next menu opens and what it draws into.
struct Opener {
    root: EmbedContent,
    frame: Frame,
    at: Rc<Cell<(f32, f32)>>,
}

impl Opener {
    /// Takes the root's turn now: what happened to its menu since its last turn (an outside click dismissed it) shows in its
    /// state, and what it was just asked goes to the host in this turn.
    fn turn(&mut self, now: Instant) {
        self.root.tick(now);
        let _ = self.root.render(&mut self.frame);
    }
}

/// What the renderer decided, known at the first size: the backend whose popups have the card's look and motion, and the
/// appearance the opener roots are made with.
struct Styled {
    popups: EmbedPopups,
    appearance: Appearance,
}

/// The click catcher of one output.
pub struct Desktop {
    attach: Attach,
    styled: Option<Styled>,
    /// The output's size in logical pixels, from the last resize; the menu reads it when it opens.
    size: Rc<Cell<(f32, f32)>>,
    entries: Rc<Vec<Entry>>,
    launcher: Rc<dyn Launcher>,
    waker: Option<Waker>,
    /// Made at the first right press.
    opener: Option<Opener>,
    /// Asked when another plugin's panel opens: the menu goes.
    dismissal: Rc<Dismissal>,
    /// Asked by the desktop-items plugin, whose files lie over this surface: a right press on the empty desktop there opens the menu.
    ask: Rc<MenuAsk>,
}

impl Desktop {
    /// The catcher of the output `attach` describes.
    pub fn new(
        attach: &Attach,
        entries: Rc<Vec<Entry>>,
        launcher: Rc<dyn Launcher>,
        dismissal: Rc<Dismissal>,
        ask: Rc<MenuAsk>,
    ) -> Self {
        Self {
            attach: attach.clone(),
            styled: None,
            size: Rc::new(Cell::new((0.0, 0.0))),
            entries,
            launcher,
            waker: None,
            opener: None,
            dismissal,
            ask,
        }
    }

    /// The root that asks for the menu, made the first time.
    fn opener(&mut self) -> Option<&mut Opener> {
        let styled = self.styled.as_ref()?;
        if self.opener.is_none() {
            let at = Rc::new(Cell::new((0.0, 0.0)));
            let menu = OpenMenu {
                at: Rc::clone(&at),
                output: Rc::clone(&self.size),
                entries: Rc::clone(&self.entries),
                launcher: Rc::clone(&self.launcher),
            };
            let mut root = EmbedContent::new(
                move || menu.clone(),
                (ROOT_SIZE, ROOT_SIZE),
                1.0,
                styled.appearance.clone(),
            );
            styled.popups.bind(root.id(), &self.attach);
            root.root_mut()
                .set_popup_backend(Rc::new(styled.popups.clone()));
            if let Some(waker) = &self.waker {
                root.set_waker(waker.clone());
            }
            self.opener = Some(Opener {
                root,
                frame: Frame::new(ROOT_SIZE as u32, ROOT_SIZE as u32),
                at,
            });
        }
        self.opener.as_mut()
    }

    /// A right press at (`x`, `y`) in the output's own logical pixels: closes the menu when it is open or being opened, and opens
    /// it with its corner there otherwise.
    fn right_press(&mut self, x: f64, y: f64, now: Instant) {
        let open = {
            let Some(opener) = self.opener() else {
                return;
            };
            // The root hears that its menu was dismissed (an outside click) in its next turn: take it now, so a press that comes
            // straight after the click that closed the menu opens it again instead of closing it a second time.
            opener.turn(now);
            opener.root.root().menus_open()
        };
        if open {
            if let Some(styled) = &self.styled {
                styled.popups.dismiss_all();
            }
            return;
        }
        let Some(opener) = self.opener.as_mut() else {
            return;
        };
        opener.at.set((x as f32, y as f32));
        // The press the root takes is at its own middle: where the menu opens is what `at` says.
        let middle = ROOT_SIZE / 2.0;
        let root = opener.root.root_mut();
        root.pointer_move(middle, middle);
        root.pointer_down(middle, middle, PointerButton::Right);
        root.pointer_up(middle, middle, PointerButton::Right);
        // The menu it asks for goes to the host in this turn.
        opener.turn(now);
    }
}

impl Content for Desktop {
    fn resize(&mut self, width: f64, height: f64, _scale: f64, caps: &Caps) {
        self.size.set((width as f32, height as f32));
        if self.styled.is_some() {
            return;
        }
        let style = card_style(&Appearance::default(), caps);
        if style.flat {
            // The popup draws with the tokens of the root that opened it, and a root takes its transparency from the process's
            // preferences: a renderer that cannot blur asks for opaque surfaces here, once, before any root exists.
            let current = Access::current();
            access::set(Access {
                reduce_transparency: true,
                ..current
            });
        }
        let popups = EmbedPopups::new(self.attach.handle.clone(), menu_look, style.motion);
        if let Some(scale) = style.zoom_from {
            popups.set_zoom_from(scale);
        }
        self.styled = Some(Styled {
            popups,
            appearance: style.appearance,
        });
    }

    fn input(&mut self, input: &Input) {
        match input {
            Input::PointerButton {
                x,
                y,
                button: bingux_shell_host::Button::Right,
                pressed: true,
            } => self.right_press(*x, *y, Instant::now()),
            other => {
                if let Some(opener) = &mut self.opener {
                    opener.root.input(other);
                }
            }
        }
    }

    fn tick(&mut self, now: Instant) {
        if let Some((x, y)) = self.ask.take() {
            self.right_press(x, y, now);
        }
        if self.dismissal.take()
            && let Some(styled) = &self.styled
        {
            styled.popups.dismiss_all();
        }
        if let Some(opener) = &mut self.opener {
            opener.turn(now);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        if self.dismissal.pending() || self.ask.pending() {
            return Some(Instant::now());
        }
        self.opener.as_ref()?.root.next_frame_due()
    }

    fn render(&mut self, _frame: &mut Frame) -> Damage {
        Damage::none()
    }

    fn wants_keyboard(&self) -> bool {
        false
    }

    fn set_waker(&mut self, waker: Waker) {
        self.dismissal.set_waker(waker.clone());
        self.ask.set_waker(waker.clone());
        self.waker = Some(waker);
    }
}

#[cfg(test)]
mod tests {
    use bingux_shell_host::Rgba;

    use super::*;

    /// A renderer with every kind of effect, and the software renderer's, which has no programs.
    const GPU: Caps = Caps {
        shadow: true,
        inset_shadow: true,
        border: true,
        background: true,
        program: true,
        reduced_motion: false,
    };
    const SOFTWARE: Caps = Caps {
        program: false,
        ..GPU
    };

    fn appearance() -> Appearance {
        Appearance {
            reduced_motion: false,
            ..Appearance::default()
        }
    }

    #[test]
    fn the_card_has_the_qml_s_corners_two_outlines_and_blur_and_no_shadow() {
        let look = menu_look(&appearance(), &GPU);
        assert!(!card_style(&appearance(), &GPU).flat);
        assert_eq!(look.radius, 20.0, "`Theme.cardRadius`");
        assert!(look.shadows.is_empty(), "no menu sets `windowShadow`");
        assert_eq!(look.background, None, "the tree paints the fill");
        assert!(look.blur.is_some(), "the compositor blurs behind the card");
        let [inner, outer] = look.borders.as_slice() else {
            panic!("an outline inside the edge and a stroke outside it");
        };
        assert_eq!((inner.width, inner.inset), (1.0, true));
        assert_eq!((outer.width, outer.inset), (1.0, false));
        assert_eq!(
            outer.colour,
            Rgba::new(0, 0, 0, 128),
            "`Theme.panelOuterOutline`: black at 0.5"
        );
        assert_eq!(
            inner.colour,
            Rgba::new(80, 80, 80, 191),
            "`Theme.outline`: rgb 80 at 0.75"
        );
    }

    #[test]
    fn the_card_fades_in_over_160_ms_and_out_over_120_ms_along_out_cubic() {
        let motion = card_style(&appearance(), &GPU).motion.expect("motion");
        assert_eq!(motion.seconds, 0.16);
        assert_eq!(motion.curve, Curve::OutCubic);
        assert_eq!(motion.slide, 0.0, "it does not slide");
        assert_eq!(motion.close, Some((0.12, Curve::OutCubic)));
    }

    #[test]
    fn the_card_grows_from_0_9_only_while_it_plays_motion() {
        assert_eq!(Desk::POPUP_INITIAL_SCALE, 0.9, "`Theme.popupOpenScale`");
        assert_eq!(
            card_style(&appearance(), &GPU).zoom_from,
            Some(f64::from(Desk::POPUP_INITIAL_SCALE)),
            "the card opens from the theme's scale"
        );
        assert_eq!(card_style(&appearance(), &SOFTWARE).zoom_from, None);
        let caps = Caps {
            reduced_motion: true,
            ..GPU
        };
        assert_eq!(card_style(&appearance(), &caps).zoom_from, None);
    }

    #[test]
    fn a_renderer_without_programs_is_flat_with_no_blur_and_no_motion() {
        let style = card_style(&appearance(), &SOFTWARE);
        let look = menu_look(&appearance(), &SOFTWARE);
        assert!(style.flat);
        assert_eq!(look.blur, None, "software rendering has no blur");
        assert_eq!(style.motion, None, "and `reducedMotion` is on with it");
        assert!(style.appearance.reduced_motion);
        let gpu = menu_look(&appearance(), &GPU);
        assert_ne!(
            look.borders[0].colour, gpu.borders[0].colour,
            "the outline is composed over the opaque fill, not translucent"
        );
        assert_eq!(look.radius, gpu.radius);
    }

    #[test]
    fn reduced_motion_from_the_compositor_or_the_environment_keeps_the_blur_and_stops_the_fade() {
        let caps = Caps {
            reduced_motion: true,
            ..GPU
        };
        let compositor = card_style(&appearance(), &caps);
        assert_eq!(compositor.motion, None);
        assert!(menu_look(&appearance(), &caps).blur.is_some());
        assert!(!compositor.flat);
        let asked_appearance = Appearance {
            reduced_motion: true,
            ..appearance()
        };
        let asked = card_style(&asked_appearance, &GPU);
        assert_eq!(asked.motion, None);
        assert!(menu_look(&asked_appearance, &GPU).blur.is_some());
    }

    #[test]
    fn the_chrome_is_the_shell_s_one_palette_in_every_scheme() {
        // `Theme.qml` has one set of surfaces: the colour scheme changes the accent and nothing a card's edge is drawn with. The look
        // is still worked out from the appearance, so a card that is up when the settings change is written again.
        let dark = menu_look(&appearance(), &GPU);
        let light = menu_look(
            &Appearance {
                scheme: bingux_ui::theme::Scheme::PreferLight,
                ..appearance()
            },
            &GPU,
        );
        assert_eq!(dark, light);
    }
}
