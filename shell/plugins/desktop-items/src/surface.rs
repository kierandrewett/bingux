//! The surface of one output: a bingux-ui root that draws the desktop folder, and the host's input and keyboard for it.
//!
//! The root is [`DesktopFolder`]: the file view of the Files app arranged on a free grid, so a file here is the tile that app
//! draws in its icon view, and selection, the rubber band, the keys, rename, the Trash and the menu of a file are that view's.
//! This content joins it to the host: the pointer and keys go to the root, the menus it opens are popups of the host
//! ([`EmbedPopups`]), the keyboard is taken while the person has been working on the desktop, and the three things only the shell
//! can do are asked of the plugin through handlers: start a file, remember a place, open the menu of the empty desktop.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bingux_shell_host::desktop::MenuAt;
use bingux_shell_host::embed::{EmbedContent, EmbedPopups, menu_look, menu_tokens};
use bingux_shell_host::panels::Dismissal;
use bingux_shell_host::{
    Attach, Caps, Content, Cursor, Curve, Damage, Frame, Input, PopupMotion, Waker,
};
use bingux_ui::access::{self, Access};
use bingux_ui::desktop::PopupChrome;
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{State, WritableUtils};
use bingux_ui::files::{Cell as FileCell, DesktopFolder};

use std::path::PathBuf;

/// What the plugin does for the surface.
pub trait Actions {
    /// Starts a file: a launcher as the application it names, anything else with its default application.
    fn open(&self, path: PathBuf);
    /// Remembers files in cells.
    fn place(&self, output: &str, placed: &[(String, FileCell)]);
    /// A right press landed on the empty desktop of `output`: the wallpaper opens the desktop menu.
    fn menu(&self, at: &MenuAt);
}

/// What an output's surface keeps for the plugin: where it is, and the cells it shows.
pub struct Shown {
    /// The surface's rectangle on the desktop, in global logical pixels: x, y, width, height.
    pub rect: Cell<(f64, f64, f64, f64)>,
    /// The cells of the files the root shows.
    pub cells: State<Arc<BTreeMap<String, FileCell>>>,
    /// The key of the output's places in the store.
    pub key: String,
    /// Wakes the content for a turn.
    pub waker: std::cell::RefCell<Option<Waker>>,
}

impl Shown {
    /// The cells changed from outside the root (a file was dropped on the desktop): the root draws them in its next turn.
    pub fn show(&self, cells: Arc<BTreeMap<String, FileCell>>) {
        let mut state = self.cells;
        state.set(cells);
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }
}

/// How the menus' cards move on a renderer with `caps`, and the appearance the root is made with: the same fade as the desktop
/// menu's card, none under reduced motion or on a renderer without `program` effects, which draws opaque surfaces.
fn popup_style(appearance: &Appearance, caps: &Caps) -> (Appearance, Option<PopupMotion>, bool) {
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
    (appearance, motion, flat)
}

/// The content of one output's surface.
pub struct ItemsContent {
    inner: EmbedContent,
    popups: EmbedPopups,
    dismissal: Rc<Dismissal>,
    shown: Rc<Shown>,
    /// The person has pressed on the desktop since a window had the keyboard: it keeps it for the arrow keys, Enter, F2 and Delete.
    engaged: Cell<bool>,
}

impl ItemsContent {
    /// The content of the output `attach` describes.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        attach: &Attach,
        host: Rc<dyn Actions>,
        folder: PathBuf,
        icon_px: u16,
        key: String,
        cells: Arc<BTreeMap<String, FileCell>>,
        dismissal: Rc<Dismissal>,
        reduced_motion: bool,
    ) -> (Self, Rc<Shown>) {
        let caps = attach.handle.caps();
        let base = Appearance {
            reduced_motion,
            ..Appearance::default()
        };
        let (appearance, motion, flat) = popup_style(&base, &caps);
        if flat {
            // A popup draws with the tokens of the root that opened it, and a root takes its transparency from the process's
            // preferences: a renderer that cannot blur asks for opaque surfaces, once, before the root exists.
            let current = Access::current();
            access::set(Access {
                reduce_transparency: true,
                ..current
            });
        }
        let cells_state: State<Arc<BTreeMap<String, FileCell>>> = State::create_global(cells);
        let shown = Rc::new(Shown {
            rect: Cell::new((
                attach.origin.0,
                attach.origin.1,
                attach.tile.width,
                attach.tile.height,
            )),
            cells: cells_state,
            key: key.clone(),
            waker: std::cell::RefCell::new(None),
        });
        let connector = attach.output.connector.clone();
        let tile = (attach.tile.x, attach.tile.y);
        let root_host = Rc::clone(&host);
        let mut inner = EmbedContent::new(
            move || {
                let (open, place, menu) = (
                    Rc::clone(&root_host),
                    Rc::clone(&root_host),
                    Rc::clone(&root_host),
                );
                let (key, connector) = (key.clone(), connector.clone());
                DesktopFolder::new(folder.clone(), cells_state)
                    .icon_px(icon_px)
                    .on_activate(move |path: PathBuf| open.open(path))
                    .on_place(move |placed: Vec<(String, FileCell)>| {
                        place.place(&key, &placed);
                    })
                    .on_background_menu(move |at: (f32, f32)| {
                        menu.menu(&MenuAt {
                            connector: connector.clone(),
                            x: tile.0 + f64::from(at.0),
                            y: tile.1 + f64::from(at.1),
                        });
                    })
            },
            (attach.tile.width as f32, attach.tile.height as f32),
            attach.output.scale,
            appearance,
        );
        inner.forward_secondary_buttons(true);
        let popups = EmbedPopups::new(attach.handle.clone(), menu_look, motion);
        popups.bind(inner.id(), attach);
        inner.root_mut().set_popup_backend(Rc::new(popups.clone()));
        (
            Self {
                inner,
                popups,
                dismissal,
                shown: Rc::clone(&shown),
                engaged: Cell::new(false),
            },
            shown,
        )
    }
}

impl Content for ItemsContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        let (x, y, ..) = self.shown.rect.get();
        self.shown.rect.set((x, y, width, height));
        self.inner.resize(width, height, scale, caps);
    }

    fn attached(&mut self, attach: &Attach) {
        self.shown.rect.set((
            attach.origin.0,
            attach.origin.1,
            attach.tile.width,
            attach.tile.height,
        ));
        self.inner.attached(attach);
    }

    fn input(&mut self, input: &Input) {
        if matches!(input, Input::PointerButton { pressed: true, .. }) {
            self.engaged.set(true);
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        if self.dismissal.take() {
            self.popups.dismiss_all();
        }
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        if self.dismissal.pending() {
            return Some(Instant::now());
        }
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        "Desktop".to_owned()
    }

    fn output_changed(&mut self, output: &bingux_shell_host::OutputInfo) {
        self.inner.output_changed(output);
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.dismissal.set_waker(waker.clone());
        *self.shown.waker.borrow_mut() = Some(waker.clone());
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        self.engaged.get() || self.inner.wants_keyboard()
    }
}
