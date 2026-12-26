//! The open folder's card (`DockFolderPopup.qml`) on the host: a popup of its own that draws [`FolderCardView`] and hears the
//! pointer and the keys.
//!
//! [`FolderCard`] is the card's model and knows nothing of the host. This is the popup around it: where the card sits over its tile,
//! the content that turns the host's input into the model's calls and its frames into the component's props, the name field's
//! state, and what the model asks of the dock ([`Event`]), queued for the plugin's next turn. The pointer is kept by the card
//! (`Handle::grab_popup_pointer`) while an app of it is carried, so the drag goes on where the card ends.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Attach, Blur, Border, Button, Caps, Content, Cursor, Curve, Damage, Frame, Handle, Hooks,
    Input, Look, PopupId, PopupMotion, PopupSpec, Rect, Rgba, Waker,
};
use bingux_ui::desktop::{FolderCardView, FolderChrome, Rename, desktop_scope, folder_card};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{EventHandler, WritableUtils, *};
use bingux_ui::style::Desk;

use crate::cards::DragIcon;
use crate::effects::{Intent, Place};
use crate::foldercard::{CardData, Event, FolderCard};
use crate::layout::POPUP_DOCK_SAFE;
use crate::plugin::tokens_of;

/// The gap between the card and the dock under it, and the room kept from the output's sides and from the bar over it
/// (`ShellPopup.qml:243-244`).
const GAP: f64 = Desk::GAP as f64;
const SIDE: f64 = Desk::GAP as f64;
const TOP: f64 = Desk::POPUP_SAFE_TOP as f64;

/// What the host hears of the card.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The model asks the dock for this. Points are in the card's own pixels; [`FolderHost::origin`] is where they lie on the output.
    Card(Event),
    /// The popup went: an outside click.
    Dismissed,
}

/// The look of the card: radius 28, the popup's fill, an outline inside and a stroke outside the edge, and the blur behind it, in
/// the scheme and accent of `appearance`. The card's content keeps its node in it as the appearance changes.
pub fn look(appearance: &Appearance, caps: &Caps) -> Look {
    let chrome = FolderChrome::of(&tokens_of(appearance, caps));
    let colour = |bytes: [u8; 4]| Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3]);
    Look {
        radius: f64::from(chrome.radius),
        background: Some(colour(chrome.surface)),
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
    }
}

/// Opens in 120 ms and goes in 170 ms, with no scale (`openMotion`, `closeMotion`, `initialRevealScale: 1`).
fn motion() -> PopupMotion {
    PopupMotion {
        seconds: 0.12,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.17, Curve::OutCubic)),
    }
}

/// What the content and the host share.
struct Shared {
    card: RefCell<FolderCard>,
    data: RefCell<CardData>,
    state: State<FolderCardView>,
    name: State<String>,
    rename: Rename,
    /// What the name field did: its text on Enter, `None` on Escape.
    field: Rc<RefCell<Vec<Option<String>>>>,
    heard: RefCell<Vec<Heard>>,
    handle: Handle,
    popup: Cell<Option<PopupId>>,
    output: Cell<Rect>,
    /// The x of the tile's middle and the top of the dock's surface: the card hangs between.
    anchor: Cell<(f64, f64)>,
    place: Cell<Rect>,
    renaming: Cell<bool>,
    grabbed: Cell<bool>,
    /// The app of the card being carried, a card of its own over the whole output.
    carried: Rc<DragIcon>,
}

impl Shared {
    /// Where the card goes at `size`: centred over its tile, 8 px over the dock, 8 px inside the output. The card is then kept
    /// clear of the room the default popup clamp keeps for the dock (`ShellPopup.qml:53,244`: `Theme.dockExclusiveHeight` of the 88 px
    /// dock and the gap), which is 16 px over the surface of a dock of the default size, and under the bar, in that order.
    fn rect_for(&self, size: (f64, f64)) -> Rect {
        let (anchor_x, surface_top) = self.anchor.get();
        let output = self.output.get();
        let preferred = surface_top - GAP - size.1;
        let safe_bottom = output.y + output.height - POPUP_DOCK_SAFE - GAP;
        let left = (anchor_x - size.0 / 2.0)
            .min(output.x + output.width - size.0 - SIDE)
            .max(output.x + SIDE);
        let top = preferred.min(safe_bottom - size.1).max(output.y + TOP);
        Rect::new(left.round(), top.round(), size.0, size.1)
    }

    fn arrange(&self, now: Instant) {
        let size = self.card.borrow().size(&self.data.borrow(), now);
        let rect = self.rect_for(size);
        let old = self.place.get();
        if ((old.width - rect.width).abs() > 0.5 || (old.height - rect.height).abs() > 0.5)
            && let Some(popup) = self.popup.get()
        {
            self.handle.resize_popup(popup, (rect.width, rect.height));
        }
        if ((old.x - rect.x).abs() > 0.5 || (old.y - rect.y).abs() > 0.5)
            && let Some(popup) = self.popup.get()
        {
            self.handle.set_popup_number(popup, "x", rect.x);
            self.handle.set_popup_number(popup, "y", rect.y);
        }
        self.place.set(rect);
        self.card.borrow_mut().set_origin((rect.x, rect.y));
    }

    /// The frame the model says, as the component's props.
    fn refresh(&self, now: Instant) {
        let renaming = self.card.borrow().renaming();
        if renaming && !self.renaming.replace(true) {
            let mut name = self.name;
            name.set(self.data.borrow().name.clone());
        }
        if !renaming {
            self.renaming.set(false);
        }
        let view = self
            .card
            .borrow()
            .view(&self.data.borrow(), Some(self.rename.clone()), now);
        let mut state = self.state;
        if *state.peek() != view {
            state.set(view);
        }
        self.settle_grab();
        self.show_carried(now);
    }

    /// The icon of the app carried out of the card follows the pointer over the output, drawn free of the card's own surface.
    fn show_carried(&self, now: Instant) {
        let carried = self.card.borrow().carried(&self.data.borrow(), now);
        match carried {
            Some(carried) => {
                let origin = self.place.get();
                self.carried.show(
                    &carried.icon,
                    (origin.x + carried.at.0, origin.y + carried.at.1),
                    carried.size,
                    carried.opacity,
                );
            }
            None => self.carried.hide(),
        }
    }

    /// The pointer is kept while an app of the card is carried.
    fn settle_grab(&self) {
        let carrying = self.card.borrow().is_carrying();
        let Some(popup) = self.popup.get() else {
            return;
        };
        if carrying && !self.grabbed.replace(true) {
            self.handle.grab_popup_pointer(popup);
        } else if !carrying && self.grabbed.replace(false) {
            self.handle.release_pointer();
        }
    }

    /// What the card and its field have to say, queued for the plugin.
    fn collect(&self, now: Instant) {
        let ended: Vec<Option<String>> = std::mem::take(&mut *self.field.borrow_mut());
        for text in ended {
            self.card.borrow_mut().end_rename_with(text);
        }
        let events = self.card.borrow_mut().take_events();
        let mut asked = false;
        for event in events {
            match event {
                Event::CommitRename => {
                    let text = self.name.peek().clone();
                    self.card.borrow_mut().end_rename_with(Some(text));
                }
                other => {
                    self.heard.borrow_mut().push(Heard::Card(other));
                    asked = true;
                }
            }
        }
        // A rename that ended produced its own events.
        let more = self.card.borrow_mut().take_events();
        for event in more {
            self.heard.borrow_mut().push(Heard::Card(event));
            asked = true;
        }
        if asked {
            crate::plugin::folder_acted();
        }
        self.refresh(now);
    }
}

/// The card's content: the model's frames through the embedded root, the host's input into the model.
struct CardContent {
    inner: EmbedContent,
    shared: Rc<Shared>,
}

impl Content for CardContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn input(&mut self, input: &Input) {
        let now = Instant::now();
        let shared = Rc::clone(&self.shared);
        let renaming = shared.card.borrow().renaming();
        {
            let data = shared.data.borrow();
            let mut card = shared.card.borrow_mut();
            match input {
                Input::PointerEnter { x, y } | Input::PointerMove { x, y } => {
                    card.pointer_move(&data, *x, *y, now);
                }
                Input::PointerLeave => card.pointer_leave(),
                Input::PointerButton {
                    x,
                    y,
                    button: Button::Left,
                    pressed,
                } => card.pointer_button(&data, *x, *y, *pressed, now),
                Input::Scroll { dx, dy, .. } => card.wheel(&data, *dx, *dy, now),
                Input::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !renaming => card.key(&data, key, modifiers.ctrl, now),
                _ => {}
            }
        }
        // The name field is a part of the embedded root: it takes the pointer and the keys while the name is renamed, and the press
        // that starts the rename is its first.
        if renaming || shared.card.borrow().renaming() {
            self.inner.input(input);
        }
        shared.collect(now);
    }

    fn tick(&mut self, now: Instant) {
        {
            let data = self.shared.data.borrow();
            self.shared.card.borrow_mut().tick(&data, now);
        }
        self.shared.arrange(now);
        self.shared.collect(now);
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let now = Instant::now();
        let card = self.shared.card.borrow().next_wake(now);
        match (card, self.inner.next_frame_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        true
    }
}

/// An open card.
pub struct FolderHost {
    shared: Rc<Shared>,
    folder: String,
}

/// How far the card's size is from nothing before the host has measured it: the card's geometry is exact, so this is never seen.
const FIRST: (f32, f32) = (300.0, 300.0);

impl FolderHost {
    /// Opens the card of `folder` over its tile: `tile` is the tile's place, `surface_top` the dock's top edge, `from` where the
    /// apps fly from (see [`Dock::folder_flight`](crate::dock::Dock::folder_flight)).
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        handle: &Handle,
        output: Rect,
        folder: &str,
        intent: Intent,
        data: CardData,
        from: Vec<(f64, f64, f64)>,
        tile: Place,
        surface_top: f64,
        reduced: bool,
        now: Instant,
    ) -> Self {
        let field: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
        let name = State::create_global(String::new());
        let rename = Rename {
            value: name,
            on_submit: EventHandler::from({
                let field = Rc::clone(&field);
                move |text: String| {
                    field.borrow_mut().push(Some(text));
                    crate::plugin::folder_acted();
                }
            }),
            on_escape: EventHandler::from({
                let field = Rc::clone(&field);
                move |()| {
                    field.borrow_mut().push(None);
                    crate::plugin::folder_acted();
                }
            }),
        };
        let card = FolderCard::new(folder, intent, from, reduced, now);
        let first = card.view(&data, None, now);
        let state = State::create_global(first);
        let shared = Rc::new(Shared {
            card: RefCell::new(card),
            data: RefCell::new(data),
            state,
            name,
            rename,
            field,
            heard: RefCell::new(Vec::new()),
            handle: handle.clone(),
            popup: Cell::new(None),
            output: Cell::new(output),
            anchor: Cell::new((tile.centre(), surface_top)),
            place: Cell::new(Rect::new(0.0, 0.0, 0.0, 0.0)),
            renaming: Cell::new(false),
            grabbed: Cell::new(false),
            carried: DragIcon::new(handle.clone()),
        });
        let size = shared.card.borrow().size(&shared.data.borrow(), now);
        let rect = shared.rect_for(size);
        shared.place.set(rect);
        shared.card.borrow_mut().set_origin((rect.x, rect.y));
        let view = shared.state;
        let mut inner = EmbedContent::new(
            move || {
                let view = view.read().clone();
                desktop_scope(folder_card(view))
            },
            (FIRST.0, FIRST.1),
            1.0,
            Appearance::default(),
        );
        inner.follow_look(look);
        let card_look = inner.look(&handle.caps());
        let content = CardContent {
            inner,
            shared: Rc::clone(&shared),
        };
        let mut spec = PopupSpec::new(
            "bingux-dock-folder",
            Rect::new(tile.x, tile.y, tile.width, tile.height),
            size,
        );
        spec.rect = Some(rect);
        spec.look = card_look;
        spec.motion = Some(motion());
        spec.close_on_escape = false;
        spec.keyboard = true;
        spec.hooks = Hooks {
            on_open: None,
            on_dismiss: Some(Rc::new({
                let shared = Rc::clone(&shared);
                move || {
                    shared.heard.borrow_mut().push(Heard::Dismissed);
                    crate::plugin::folder_acted();
                }
            })),
            ..Hooks::default()
        };
        let id = handle.open_popup(spec, Box::new(content));
        shared.popup.set(Some(id));
        shared.refresh(now);
        Self {
            shared,
            folder: folder.to_owned(),
        }
    }

    /// The output changed size or place: the card hangs from its tile inside the output as it now is.
    pub fn set_output(&self, output: Rect, now: Instant) {
        self.shared.output.set(output);
        self.shared.arrange(now);
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    /// The card's place on the output, and the x of the tile it hangs from.
    pub fn place(&self) -> (Place, f64) {
        let rect = self.shared.place.get();
        (
            Place {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            },
            self.shared.anchor.get().0,
        )
    }

    /// Where the card's top left corner is on the output.
    pub fn origin(&self) -> (f64, f64) {
        let rect = self.shared.place.get();
        (rect.x, rect.y)
    }

    /// What the dock asked for when it opened the folder again with the card up.
    pub fn apply(&self, intent: Intent, now: Instant) {
        self.shared.card.borrow_mut().apply(intent, now);
        self.shared.refresh(now);
    }

    pub fn go_to_page(&self, page: usize, now: Instant) {
        let data = self.shared.data.borrow();
        self.shared.card.borrow_mut().go_to_page(&data, page, now);
        drop(data);
        self.shared.refresh(now);
    }

    /// The dock's drag is over the card at `x` (the card's pixels), or not.
    pub fn dock_drag_over(&self, x: Option<f64>, now: Instant) {
        let data = self.shared.data.borrow();
        self.shared.card.borrow_mut().dock_drag_over(&data, x, now);
    }

    /// The drop index of a point of the card (a drag of the dock).
    pub fn index_at(&self, x: f64, y: f64, now: Instant) -> usize {
        let data = self.shared.data.borrow();
        self.shared.card.borrow().index_at(&data, x, y, now)
    }

    /// The dock moved, or its apps did: the card draws what it now holds, and hangs from the tile where it now is.
    pub fn sync(&self, data: CardData, tile: Place, surface_top: f64, now: Instant) {
        self.shared.anchor.set((tile.centre(), surface_top));
        *self.shared.data.borrow_mut() = data;
        {
            let data = self.shared.data.borrow();
            self.shared.card.borrow_mut().sync(&data, now);
        }
        self.shared.arrange(now);
        self.shared.refresh(now);
    }

    /// The app of the dock being dragged over the card, as its icon, the pointer in the card's pixels and its size.
    pub fn set_dock_drag(
        &self,
        drag: Option<(String, (f64, f64), f64)>,
        drop_index: Option<usize>,
    ) {
        let mut data = self.shared.data.borrow_mut();
        data.dock_drag = drag;
        data.drop_index = drop_index;
    }

    /// What the card asked of the dock since the last call.
    pub fn take_heard(&self) -> Vec<Heard> {
        std::mem::take(&mut *self.shared.heard.borrow_mut())
    }

    pub fn close(&self) {
        self.shared.carried.hide();
        if let Some(popup) = self.shared.popup.take() {
            self.shared.handle.close_popup(popup);
        }
    }
}
