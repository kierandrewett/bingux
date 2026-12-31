//! The carrier: one invisible surface on each output, which is where the window menu's popups come from.
//!
//! A bingux-ui menu is asked for by a root (`Overlays::show_desk_menu`) and drawn by the host as a popup of its own, over an
//! outside-click catcher, placed by the component (`design/surfaces/menu.md`). The window menu is asked for by the compositor, not
//! by a press on a root of the plugin, so each output has a small root that stands for it: it is there for the plugin's whole life,
//! it draws nothing, and a request makes it take one press at its middle that opens the menu at the place the request names.
//! The same surface gives the plugin the outputs (`Attach::output`), which the cards of the dialog, the labels and the
//! introduction are placed on.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, EmbedPopups, menu_look};
use bingux_shell_host::panels::{Dismissal, Dismissals};
use bingux_shell_host::{
    Attach, Caps, Content, Curve, Damage, Frame, Input, Nid, OutputInfo, PopupMotion, Waker,
};
use bingux_ui::desktop::{DeskMenuAt, desk_menu, desk_menu_item, desk_menu_separator};
use bingux_ui::embed::PointerButton;
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, rect,
};
use bingux_ui::prelude::use_overlays;

use crate::rows::{Action, Row};
use crate::style::{Style, card_style};

/// How long the window menu takes to open: `WindowMenu.qml:16`.
const OPEN_SECONDS: f64 = 0.08;

/// The root's size in logical pixels: it only has to take one press, so it is as small as it can be.
const ROOT_SIZE: f32 = 8.0;

/// A menu to open.
pub struct MenuRequest {
    /// The corner of the card, in the output's own logical pixels.
    pub at: (f32, f32),
    pub rows: Vec<Row>,
    /// What choosing a row does.
    pub choose: Rc<dyn Fn(Action)>,
}

/// What an output's carrier shares with the plugin.
pub struct Shared {
    pub attach: Attach,
    /// The output as the compositor has it now: `attach.output` is how it was when the carrier was made, and a mode or scale
    /// change after that arrives through [`Content::output_changed`].
    output: RefCell<OutputInfo>,
    pending: RefCell<Option<MenuRequest>>,
    waker: RefCell<Option<Waker>>,
    /// Asked when another plugin's panel opens: the menu goes.
    dismissal: Rc<Dismissal>,
}

impl Shared {
    /// The output, as it is now.
    pub fn output(&self) -> OutputInfo {
        self.output.borrow().clone()
    }

    /// Asks for a menu: it opens in the host's next turn.
    pub fn open(&self, request: MenuRequest) {
        *self.pending.borrow_mut() = Some(request);
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }
}

/// Every output's carrier, by the output's node.
pub type Carriers = Rc<RefCell<BTreeMap<Nid, Rc<Shared>>>>;

/// The root that opens a menu: a press on it shows the request in `request`.
#[derive(Clone)]
struct OpenMenu {
    request: Rc<RefCell<Option<MenuRequest>>>,
    output: Rc<Cell<(f32, f32)>>,
}

impl PartialEq for OpenMenu {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.request, &other.request)
    }
}

impl Component for OpenMenu {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        let (request, output) = (Rc::clone(&self.request), Rc::clone(&self.output));
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                let Some(request) = request.borrow_mut().take() else {
                    crate::trace(
                        "window-menu: the carrier root was pressed with no request waiting",
                    );
                    return;
                };
                let items = request
                    .rows
                    .iter()
                    .map(|row| match row {
                        Row::Item {
                            label,
                            action,
                            checked,
                            enabled,
                        } => {
                            let (action, choose) = (*action, Rc::clone(&request.choose));
                            desk_menu_item(*label, move |()| choose(action))
                                .checked(*checked)
                                .enabled(*enabled)
                        }
                        Row::Separator => desk_menu_separator(),
                    })
                    .collect();
                let (width, height) = output.get();
                let menu = desk_menu(items)
                    .compact()
                    .output(width, height)
                    .open_ms((OPEN_SECONDS * 1000.0) as u64)
                    .name("Window menu");
                overlays.show_desk_menu(DeskMenuAt::Point(request.at), menu);
            })
    }
}

/// The content of an output's carrier.
struct Carrier {
    shared: Rc<Shared>,
    carriers: Carriers,
    changed: Rc<dyn Fn()>,
    request: Rc<RefCell<Option<MenuRequest>>>,
    output: Rc<Cell<(f32, f32)>>,
    root: Option<EmbedContent>,
    popups: Option<EmbedPopups>,
}

impl Carrier {
    fn start(&mut self, caps: &Caps) {
        let Style { appearance, flat } = card_style(caps);
        let motion = (!flat && !appearance.reduced_motion).then_some(PopupMotion {
            seconds: OPEN_SECONDS,
            curve: Curve::OutCubic,
            slide: 0.0,
            close: Some((0.12, Curve::OutCubic)),
        });
        let popups = EmbedPopups::new(self.shared.attach.handle.clone(), menu_look, motion);
        let menu = OpenMenu {
            request: Rc::clone(&self.request),
            output: Rc::clone(&self.output),
        };
        let mut root = EmbedContent::new(
            move || menu.clone(),
            (ROOT_SIZE, ROOT_SIZE),
            1.0,
            appearance,
        );
        popups.bind(root.id(), &self.shared.attach);
        root.root_mut().set_popup_backend(Rc::new(popups.clone()));
        if let Some(waker) = self.shared.waker.borrow().as_ref() {
            root.set_waker(waker.clone());
        }
        self.popups = Some(popups);
        self.root = Some(root);
    }

    /// Takes the output's size from what the plugin holds of it, which is what the menu is kept inside.
    fn remember_output(&self) {
        let output = self.shared.output.borrow();
        self.output.set((output.width as f32, output.height as f32));
    }

    /// Puts the menu away when another panel's opening asked for it.
    fn take_dismissal(&mut self) {
        if self.shared.dismissal.take()
            && let Some(popups) = self.popups.as_ref()
        {
            popups.dismiss_all();
        }
    }

    /// Takes a waiting request: the root is pressed at its middle, and opens the menu.
    fn take_request(&mut self) {
        let Some(request) = self.shared.pending.borrow_mut().take() else {
            return;
        };
        let Some(root) = self.root.as_mut() else {
            crate::trace("window-menu: a request found the carrier with no root, and is dropped");
            return;
        };
        *self.request.borrow_mut() = Some(request);
        let middle = ROOT_SIZE / 2.0;
        let root = root.root_mut();
        root.pointer_move(middle, middle);
        root.pointer_down(middle, middle, PointerButton::Right);
        root.pointer_up(middle, middle, PointerButton::Right);
    }
}

impl Drop for Carrier {
    fn drop(&mut self) {
        if let (Some(root), Some(popups)) = (self.root.as_ref(), self.popups.as_ref()) {
            popups.unbind(root.id());
        }
        self.carriers
            .borrow_mut()
            .remove(&self.shared.attach.output.id);
        (self.changed)();
    }
}

impl Content for Carrier {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.remember_output();
        if self.root.is_none() {
            self.start(caps);
        }
        if let Some(root) = self.root.as_mut() {
            root.resize(width, height, scale, caps);
        }
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        self.shared.output.borrow_mut().clone_from(output);
        self.remember_output();
    }

    fn input(&mut self, input: &Input) {
        if let Some(root) = self.root.as_mut() {
            root.input(input);
        }
    }

    fn tick(&mut self, now: Instant) {
        self.take_dismissal();
        self.take_request();
        if let Some(root) = self.root.as_mut() {
            root.tick(now);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        if self.shared.pending.borrow().is_some() || self.shared.dismissal.pending() {
            return Some(Instant::now());
        }
        self.root.as_ref().and_then(Content::next_frame_due)
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        match self.root.as_mut() {
            Some(root) => root.render(frame),
            None => Damage::none(),
        }
    }

    fn set_waker(&mut self, waker: Waker) {
        *self.shared.waker.borrow_mut() = Some(waker.clone());
        self.shared.dismissal.set_waker(waker.clone());
        if let Some(root) = self.root.as_mut() {
            root.set_waker(waker);
        }
    }
}

/// The content for the surface of the output `attach` describes, registered in `carriers`.
pub fn content(
    attach: &Attach,
    carriers: &Carriers,
    dismissals: &Dismissals,
    changed: Rc<dyn Fn()>,
) -> Box<dyn Content> {
    let shared = Rc::new(Shared {
        attach: attach.clone(),
        output: RefCell::new(attach.output.clone()),
        pending: RefCell::new(None),
        waker: RefCell::new(None),
        dismissal: dismissals.register(),
    });
    carriers
        .borrow_mut()
        .insert(attach.output.id, Rc::clone(&shared));
    changed();
    Box::new(Carrier {
        shared,
        carriers: Rc::clone(carriers),
        changed,
        request: Rc::new(RefCell::new(None)),
        output: Rc::new(Cell::new((0.0, 0.0))),
        root: None,
        popups: None,
    })
}
