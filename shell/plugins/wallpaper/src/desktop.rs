//! The bare desktop: the surface that hears a right click and opens the desktop menu.
//!
//! The surface draws nothing. It is a click catcher over the whole output at the background band (its picture is one transparent
//! pixel stretched over it), under every window and bar, so it hears only the clicks that land on empty desktop. It is there
//! whether or not a picture is set, which is what lets the menu open over the compositor's own background.
//!
//! A right press opens the menu where the pointer is. The menu is the shell's menu component (`bingux_ui::desktop::desk_menu`, in
//! its list layout, with compact rows as `DesktopMenu.qml` has): a small root that exists while the menu is open asks for it with
//! `Overlays::show_desk_menu`, and the popup backend of the host draws the card as a node of its own over an outside-click
//! catcher. The component places the card (its corner at the pointer, slid in from an edge that is too near and never flipped,
//! clear of the bar and the dock's room) and owns the keys, so the host adds no placement policy of its own. When the menu has
//! closed the root is dropped.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::{
    Attach, Blur, Border, Caps, Content, Curve, Damage, Frame, Input, Look, PopupMotion, Rgba,
    Waker,
};
use bingux_ui::access::{self, Access};
use bingux_ui::desktop::{DeskMenuAt, PopupChrome, desk_menu, desk_menu_item};
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, rect,
};
use bingux_ui::embed::{Appearance, PointerButton};
use bingux_ui::prelude::use_overlays;
use bingux_ui::theme::{Tokens, accent_named};

use crate::menu::{Entry, Launcher, dispatch};

/// How long the opener root outlives its menu: the popup fades out while it still reads the root's state.
const LINGER: Duration = Duration::from_millis(500);

/// How often the root is looked at while its menu is open.
const POLL: Duration = Duration::from_millis(100);

/// How long a root is given to open a menu before it is dropped as one that never will.
const GIVE_UP: Duration = Duration::from_secs(3);

/// How the menu's card looks and moves on one renderer, and what the roots that draw it are told.
#[derive(Clone, Debug, PartialEq)]
pub struct CardStyle {
    /// The card's node effects: its corners, the 1 px outline inside the edge, the 1 px black stroke outside it and the blur
    /// behind (`ShellPopup.qml`, `PanelOutline.qml`). No shadow: the QML's menus set no `windowShadow`.
    pub look: Look,
    /// How the card appears and goes: it fades in over 160 ms and out over 120 ms, both along out cubic (`Theme.popupOpenMotion`,
    /// `Theme.popupCloseMotion`). None when motion is off.
    pub motion: Option<PopupMotion>,
    /// The renderer has no `program` effects, so no blur: the card and its rows take the flat palette (opaque, `Theme.flatSurfaces`)
    /// and every motion is off, as the QML does under software rendering (`Theme.qml:82,233`).
    pub flat: bool,
    /// The appearance the roots are made with: the one asked for, with motion off when the compositor, the environment or a flat
    /// renderer says so.
    pub appearance: Appearance,
}

/// The style of the card on a renderer with `caps`, for `appearance`.
///
/// The card only fades. The QML also scales it from 0.9 about its top middle (`ShellPopup.qml:97-98,121-129`), which waits for
/// Gnoblin to take a pivot on a node: it scales about the node's middle, and the card would grow from the wrong place.
pub fn card_style(appearance: &Appearance, caps: &Caps) -> CardStyle {
    let flat = !caps.program;
    let mut appearance = appearance.clone();
    appearance.reduced_motion |= caps.reduced_motion || flat;
    let accent = accent_named(&appearance.accent).unwrap_or("blue");
    let access = Access::current();
    let tokens = Tokens::with_access(
        accent,
        appearance.scheme,
        Access {
            reduced_motion: appearance.reduced_motion,
            reduce_transparency: flat || access.reduce_transparency,
            ..access
        },
    );
    let chrome = PopupChrome::of(&tokens);
    let colour = |bytes: [u8; 4]| Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3]);
    let look = Look {
        radius: f64::from(chrome.radius),
        background: None,
        shadows: Vec::new(),
        borders: vec![
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outline),
                inset: true,
            },
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outer_outline),
                inset: false,
            },
        ],
        blur: chrome.blur.then(Blur::default),
    };
    let motion = (chrome.open_ms > 0 || chrome.close_ms > 0).then(|| PopupMotion {
        seconds: chrome.open_ms as f64 / 1000.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((chrome.close_ms as f64 / 1000.0, Curve::OutCubic)),
    });
    CardStyle {
        look,
        motion,
        flat,
        appearance,
    }
}

/// The root that opens the menu: a press anywhere on it shows the entries at the place the content left in `at`, on an output of
/// `output` logical pixels.
#[derive(Clone)]
struct OpenMenu {
    at: Rc<Cell<(f32, f32)>>,
    output: (f32, f32),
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
            self.output,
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
                let menu = desk_menu(items)
                    .compact()
                    .output(output.0, output.1)
                    .name("Desktop menu");
                overlays.show_desk_menu(DeskMenuAt::Desktop(at.get()), menu);
            })
    }
}

/// The root's size in logical pixels: it only has to take one press, so it is as small as it can be.
const ROOT_SIZE: f32 = 8.0;

/// A menu that is open: the root that asked for it, and what it needs to be dropped when it has closed.
struct Open {
    root: EmbedContent,
    frame: Frame,
    since: Instant,
    /// When the root is next looked at to see whether its menu has closed.
    poll: Instant,
    /// A popup of the menu has been seen open.
    seen: bool,
    /// When the last popup was seen to have closed.
    closed: Option<Instant>,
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
    appearance: Appearance,
    styled: Option<Styled>,
    /// The output's size in logical pixels, from the last resize.
    size: (f32, f32),
    entries: Rc<Vec<Entry>>,
    launcher: Rc<dyn Launcher>,
    waker: Option<Waker>,
    open: Option<Open>,
}

impl Desktop {
    /// The catcher of the output `attach` describes.
    pub fn new(attach: &Attach, entries: Rc<Vec<Entry>>, launcher: Rc<dyn Launcher>) -> Self {
        Self {
            attach: attach.clone(),
            appearance: Appearance::default(),
            styled: None,
            size: (0.0, 0.0),
            entries,
            launcher,
            waker: None,
            open: None,
        }
    }

    /// Opens the menu with its corner at (`x`, `y`) in the output's own logical pixels.
    fn open_at(&mut self, x: f64, y: f64, now: Instant) {
        let Some(styled) = &self.styled else {
            return;
        };
        if self.open.is_some() {
            return;
        }
        let menu = OpenMenu {
            at: Rc::new(Cell::new((x as f32, y as f32))),
            output: self.size,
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
        // The press the root takes is at its own middle: where the menu opens is what `at` says.
        let middle = ROOT_SIZE / 2.0;
        root.root_mut().pointer_move(middle, middle);
        root.root_mut()
            .pointer_down(middle, middle, PointerButton::Right);
        root.root_mut()
            .pointer_up(middle, middle, PointerButton::Right);
        self.open = Some(Open {
            root,
            frame: Frame::new(ROOT_SIZE as u32, ROOT_SIZE as u32),
            since: now,
            poll: now + POLL,
            seen: false,
            closed: None,
        });
    }

    /// Drops the root once its menu has closed and had time to fade.
    fn settle(&mut self, now: Instant) {
        let (Some(open), Some(styled)) = (&mut self.open, &self.styled) else {
            return;
        };
        let popups = styled.popups.open_count();
        if popups > 0 {
            open.seen = true;
            open.closed = None;
        } else if open.seen && open.closed.is_none() {
            open.closed = Some(now);
        }
        let done = open
            .closed
            .is_some_and(|at| now.duration_since(at) >= LINGER)
            || (!open.seen && now.duration_since(open.since) >= GIVE_UP);
        if done && let Some(open) = self.open.take() {
            styled.popups.unbind(open.root.id());
        }
    }
}

impl Content for Desktop {
    fn resize(&mut self, width: f64, height: f64, _scale: f64, caps: &Caps) {
        self.size = (width as f32, height as f32);
        if self.styled.is_some() {
            return;
        }
        let style = card_style(&self.appearance, caps);
        if style.flat {
            // The popup draws with the tokens of the root that opened it, and a root takes its transparency from the process's
            // preferences: a renderer that cannot blur asks for opaque surfaces here, once, before any root exists.
            let current = Access::current();
            access::set(Access {
                reduce_transparency: true,
                ..current
            });
        }
        self.styled = Some(Styled {
            popups: EmbedPopups::new(self.attach.handle.clone(), style.look, style.motion),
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
            } => self.open_at(*x, *y, Instant::now()),
            other => {
                if let Some(open) = &mut self.open {
                    open.root.input(other);
                }
            }
        }
    }

    fn tick(&mut self, now: Instant) {
        if let Some(open) = &mut self.open {
            open.root.tick(now);
            open.poll = now + POLL;
            let _ = open.root.render(&mut open.frame);
        }
        self.settle(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let open = self.open.as_ref()?;
        Some(
            open.root
                .next_frame_due()
                .map_or(open.poll, |due| due.min(open.poll)),
        )
    }

    fn render(&mut self, _frame: &mut Frame) -> Damage {
        Damage::none()
    }

    fn wants_keyboard(&self) -> bool {
        false
    }

    fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }
}

#[cfg(test)]
mod tests {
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
        let style = card_style(&appearance(), &GPU);
        assert!(!style.flat);
        assert_eq!(style.look.radius, 20.0, "`Theme.cardRadius`");
        assert!(style.look.shadows.is_empty(), "no menu sets `windowShadow`");
        assert_eq!(style.look.background, None, "the tree paints the fill");
        assert!(
            style.look.blur.is_some(),
            "the compositor blurs behind the card"
        );
        let [inner, outer] = style.look.borders.as_slice() else {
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
    fn a_renderer_without_programs_is_flat_with_no_blur_and_no_motion() {
        let style = card_style(&appearance(), &SOFTWARE);
        assert!(style.flat);
        assert_eq!(style.look.blur, None, "software rendering has no blur");
        assert_eq!(style.motion, None, "and `reducedMotion` is on with it");
        assert!(style.appearance.reduced_motion);
        let gpu = card_style(&appearance(), &GPU);
        assert_ne!(
            style.look.borders[0].colour, gpu.look.borders[0].colour,
            "the outline is composed over the opaque fill, not translucent"
        );
        assert_eq!(style.look.radius, gpu.look.radius);
    }

    #[test]
    fn reduced_motion_from_the_compositor_or_the_environment_keeps_the_blur_and_stops_the_fade() {
        let compositor = card_style(
            &appearance(),
            &Caps {
                reduced_motion: true,
                ..GPU
            },
        );
        assert_eq!(compositor.motion, None);
        assert!(compositor.look.blur.is_some());
        assert!(!compositor.flat);
        let asked = card_style(
            &Appearance {
                reduced_motion: true,
                ..appearance()
            },
            &GPU,
        );
        assert_eq!(asked.motion, None);
        assert!(asked.look.blur.is_some());
    }
}
