//! The seam between popups and the windowing system.
//!
//! [`PopupBackend`] is what the library needs: open a window against a parent, resize it, close
//! it, and hear back when it exists, when it was refused and when the compositor dismissed it.
//! [`WaylandBackend`](super::wayland::WaylandBackend) does it with Freya windows made as
//! `xdg_popup`s (feature `winit`); a host with surfaces of its own implements the trait
//! ([`embed`](crate::embed)); the tests use a fake one that records the calls and lets a test play
//! the compositor.

use std::rc::Rc;

use freya::prelude::*;

use super::PopupContent;
use super::place::PopupRequest;

/// Names one popup to the backend that opened it.
pub type Token = u64;

/// What happens to a popup that the panel it came from has to hear about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PopupEvent {
    /// The surface exists and is showing.
    Ready,
    /// The host would not make it. The content is drawn in the opener's own surface instead.
    Refused,
    /// The host took it away: a press elsewhere, the parent unmapped, another grab. The opener
    /// closes the menu.
    Dismissed,
}

/// What a popup is a popup of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Parent {
    /// A root of the host: its anchor is in that root's coordinates. The number is the id the
    /// host gave the root ([`EmbedRoot::id`](crate::embed::EmbedRoot::id) for an embed root).
    Window(u64),
    /// Another popup: its anchor is in that popup's card coordinates.
    Popup(Token),
}

/// Everything a backend needs to make one popup: where it goes, what it is a popup of, how to
/// draw its content, and how to tell its opener what became of it.
pub struct OpenRequest {
    pub(crate) placement: PopupRequest,
    pub(crate) parent: Parent,
    pub(crate) content: PopupContent,
    /// What the popup's tree reads: the contexts visible where the popup was asked for.
    pub(crate) contexts: ContextSnapshot,
    /// Added to a pointer position of the popup to get one in the opener's coordinates.
    pub(crate) origin: (f32, f32),
    pub(crate) on_event: Rc<dyn Fn(PopupEvent)>,
    /// Whether the popup takes the keyboard while it is up. A menu that only shows (the layout menu while Super+Space cycles
    /// it) leaves the keyboard with the window it was in.
    pub(crate) keyboard: bool,
    /// The backend's [`gutter`](PopupBackend::gutter) when the popup was asked for.
    #[cfg(feature = "embed")]
    pub(crate) gutter: f32,
    /// The embed root the popup grew from, through any popups between: the root whose contexts the popup's tree reads. `None`
    /// for a popup that is not an embed root's.
    #[cfg(feature = "embed")]
    pub(crate) window: Option<u64>,
}

impl OpenRequest {
    /// Whether the popup takes the keyboard while it is up: false for a menu that is only shown (`DeskMenu::passive`).
    pub fn takes_keyboard(&self) -> bool {
        self.keyboard
    }
}

#[cfg(feature = "embed")]
impl OpenRequest {
    /// Where the popup goes. `placement().anchor` is in the coordinates of [`parent`](Self::parent)
    /// (logical pixels); `size` is the card, without the gutter of [`PopupBackend::gutter`].
    pub fn placement(&self) -> &PopupRequest {
        &self.placement
    }

    /// What the popup is a popup of.
    pub fn parent(&self) -> Parent {
        self.parent
    }

    /// The embed root the popup grew from, through any popups between ([`EmbedRoot::id`](crate::embed::EmbedRoot::id)): the
    /// root whose state the popup's tree reads, and so the one it cannot outlive. `None` when the opener is not an embed root.
    pub fn window(&self) -> Option<u64> {
        self.window
    }

    /// The transparent margin the card is drawn inside, on each side (the backend's
    /// [`gutter`](PopupBackend::gutter)). The surface is the card's size plus twice this, and
    /// is placed this far above and left of the anchor-relative position of the card.
    pub fn gutter(&self) -> f32 {
        self.gutter
    }

    /// Tells the opener what became of the popup: [`PopupEvent::Ready`] once its surface is up,
    /// [`PopupEvent::Refused`] if the host will not make it, [`PopupEvent::Dismissed`] when the
    /// host takes it away (an outside click, Escape on the grab). The panel answers `Dismissed`
    /// by closing the menu; the host then gets a [`PopupBackend::close`]. Call it on the thread
    /// that runs the roots, outside a render.
    pub fn notify(&self, event: PopupEvent) {
        (self.on_event)(event);
    }

    /// The `notify` callback, for a host that keeps it beyond the request.
    pub fn notifier(&self) -> Rc<dyn Fn(PopupEvent)> {
        self.on_event.clone()
    }
}

/// How a host with surfaces of its own opens the popups of a tree: menus, submenus, dropdown
/// lists, popovers.
///
/// A [`Panel`](crate::shell::panel::Panel) that would draw a popup inside its own surface asks
/// the backend installed for its root instead ([`EmbedRoot::set_popup_backend`](
/// crate::embed::EmbedRoot::set_popup_backend)). The backend makes a surface placed against the
/// anchor, draws the card in it with [`EmbedRoot::popup`](crate::embed::EmbedRoot::popup) (a
/// second root that shares the opener's reactive state), and tells the opener what happens to it
/// through [`OpenRequest::notify`]. The opener keeps the keyboard: the host sends the keys it gets
/// for a popup to the root the popup grew from.
///
/// All methods run on the thread that runs the roots.
pub trait PopupBackend {
    /// Whether popups can be opened now. A backend that says no leaves the popup in its opener.
    fn available(&self) -> bool;
    /// Logical pixels of transparent surface the host gives the card on each side, for a shadow
    /// drawn in the buffer. The card is drawn this far in from the popup root's corner: a host
    /// that draws shadows as node effects returns 0 and makes tight buffers.
    fn gutter(&self) -> f32 {
        0.0
    }
    /// Starts opening a popup and returns its token. Call [`OpenRequest::notify`] with `Ready`
    /// or `Refused` once. The backend is called from a component's render or handler: it must
    /// not block, and must not touch the opener's root from inside this call.
    fn open(&self, request: OpenRequest) -> Token;
    /// Gives the popup's card a new size: `placement` is the request the opener now wants, the same anchor and
    /// rules as when it opened with the card's new size (logical pixels, without the gutter). A card anchored at
    /// its bottom or right edge keeps that edge, so the backend places it again, not only resizes it.
    fn resize(&self, token: Token, placement: &PopupRequest);
    /// Closes the popup and every popup opened from it, the newest first.
    fn close(&self, token: Token);
}

/// Records a popup in the window stack, above its parent.
#[cfg(any(feature = "winit", test))]
pub(super) fn register(token: Token, parent: Parent) {
    crate::layers::with_stack(|stack| {
        let parent_id = match parent {
            Parent::Window(id) => {
                if !stack.contains(id) {
                    stack.open(
                        id,
                        crate::layers::WindowKind::Toplevel,
                        None,
                        false,
                        "window",
                    );
                }
                id
            }
            Parent::Popup(parent) => stack_id(parent),
        };
        stack.open(
            stack_id(token),
            crate::layers::WindowKind::Popup,
            Some(parent_id),
            false,
            "popup",
        );
    });
}

/// A popup's id in the window stack: popups are not winit windows until they open, so they are
/// numbered apart from them.
#[cfg(any(feature = "winit", test))]
pub(super) fn stack_id(token: Token) -> u64 {
    (1 << 62) | token
}
