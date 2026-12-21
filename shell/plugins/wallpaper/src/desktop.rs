//! The bare desktop: the surface that hears a right click and opens the desktop menu.
//!
//! The surface draws nothing. It is a click catcher over the whole output at the background band (its picture is one transparent
//! pixel stretched over it), under every window and bar, so it hears only the clicks that land on empty desktop. It is there
//! whether or not a picture is set, which is what lets the menu open over the compositor's own background.
//!
//! A right press opens the menu where the pointer is. The menu is a bingux-ui menu: a small root that exists while the menu is
//! open asks for it with `Overlays::show_menu`, and the popup backend of the host draws it as a node of its own over an
//! outside-click catcher. When the menu has closed the root is dropped.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::{EmbedContent, EmbedPopups, Placement};
use bingux_shell_host::{
    Attach, Blur, Border, Caps, Content, Curve, Damage, Frame, Input, Look, PopupMotion, Rgba,
    Waker,
};
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, rect,
};
use bingux_ui::embed::{Appearance, PointerButton};
use bingux_ui::prelude::{menu_item, use_overlays};

use crate::menu::{Entry, Launcher, dispatch};

/// The room popups keep clear of the output's edges: the bar and the gap under it at the top, the dock's room and the gap above
/// it at the bottom, the gap at each side (`ShellPopup.qml`: `popupSafeTop`, `popupDockSafeBottom`, the 8 px side margin). The
/// bottom is kept whether or not a dock is shown, as the QML does.
pub const SAFE: [f32; 4] = [40.0, 8.0, 112.0, 8.0];

/// How long the opener root outlives its menu: the popup fades out while it still reads the root's state.
const LINGER: Duration = Duration::from_millis(500);

/// How often the root is looked at while its menu is open.
const POLL: Duration = Duration::from_millis(100);

/// How long a root is given to open a menu before it is dropped as one that never will.
const GIVE_UP: Duration = Duration::from_secs(3);

/// The look of the menu's card (`ShellPopup.qml`, `PanelOutline.qml`): radius 20, a 1 px outline inside the edge, a 1 px black
/// stroke outside it, and the blur behind.
pub fn card_look() -> Look {
    Look {
        radius: 20.0,
        background: None,
        shadows: Vec::new(),
        borders: vec![
            Border {
                width: 1.0,
                offset: 0.0,
                colour: Rgba::new(80, 80, 80, 191),
                inset: true,
            },
            Border {
                width: 1.0,
                offset: 0.0,
                colour: Rgba::new(0, 0, 0, 128),
                inset: false,
            },
        ],
        blur: Some(Blur::default()),
    }
}

/// How the card appears and goes: it fades in over 160 ms and out over 120 ms, both along out cubic (`Theme.popupOpenMotion`,
/// `Theme.popupCloseMotion`).
pub fn card_motion() -> PopupMotion {
    PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.12, Curve::OutCubic)),
    }
}

/// The root that opens the menu: a press anywhere on it shows the entries at the place the content left in `at`.
#[derive(Clone)]
struct OpenMenu {
    at: Rc<Cell<(f32, f32)>>,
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
        let (at, entries, launcher) = (
            Rc::clone(&self.at),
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
                        menu_item(entry.label, move |()| {
                            dispatch(&entry, &*launcher);
                        })
                    })
                    .collect();
                overlays.show_menu(at.get(), items);
            })
    }
}

/// The root's size in logical pixels: it only has to take one press, so it is as small as it can be.
const ROOT_SIZE: f32 = 8.0;

/// A root that shows nothing, made only to be dropped.
#[derive(Clone, PartialEq)]
struct Idle;

impl Component for Idle {
    fn render(&self) -> impl IntoElement {
        rect()
    }
}

thread_local! {
    static WARM: Cell<bool> = const { Cell::new(false) };
}

/// Makes what the first root of this thread has to make, once: the interface fonts and the text engine that lays text out with
/// them (bingux-ui shares them between the roots of a thread). Without this the first right click pays for them, which is
/// well over a second on a busy machine, and the menu comes up late. It is done once the desktop has its picture, so it never
/// delays the first thing a session shows.
pub fn warm_up() {
    if WARM.replace(true) {
        return;
    }
    drop(EmbedContent::new(
        || Idle,
        (ROOT_SIZE, ROOT_SIZE),
        1.0,
        Appearance::default(),
    ));
}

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

/// The click catcher of one output.
pub struct Desktop {
    attach: Attach,
    popups: EmbedPopups,
    entries: Rc<Vec<Entry>>,
    launcher: Rc<dyn Launcher>,
    waker: Option<Waker>,
    open: Option<Open>,
}

impl Desktop {
    /// The catcher of the output `attach` describes.
    pub fn new(attach: &Attach, entries: Rc<Vec<Entry>>, launcher: Rc<dyn Launcher>) -> Self {
        let popups = EmbedPopups::new(attach.handle.clone(), card_look(), Some(card_motion()));
        popups.set_placement(Placement {
            safe: SAFE,
            flip: false,
        });
        Self {
            attach: attach.clone(),
            popups,
            entries,
            launcher,
            waker: None,
            open: None,
        }
    }

    /// Opens the menu with its corner at (`x`, `y`) in the output's own logical pixels.
    fn open_at(&mut self, x: f64, y: f64, now: Instant) {
        if self.open.is_some() {
            return;
        }
        let at = Rc::new(Cell::new((x as f32, y as f32)));
        let menu = OpenMenu {
            at,
            entries: Rc::clone(&self.entries),
            launcher: Rc::clone(&self.launcher),
        };
        let mut root = EmbedContent::new(
            move || menu.clone(),
            (ROOT_SIZE, ROOT_SIZE),
            1.0,
            Appearance::default(),
        );
        self.popups.bind(root.id(), &self.attach);
        root.root_mut()
            .set_popup_backend(Rc::new(self.popups.clone()));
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
        let Some(open) = &mut self.open else {
            return;
        };
        let popups = self.popups.open_count();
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
            self.popups.unbind(open.root.id());
        }
    }
}

impl Content for Desktop {
    fn resize(&mut self, _width: f64, _height: f64, _scale: f64, _caps: &Caps) {}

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
