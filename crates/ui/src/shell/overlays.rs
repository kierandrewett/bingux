//! Window overlays: alert dialogs (`AdwAlertDialog`, SwiftUI `.alert`)
//! and toasts (`AdwToast`), shown by any component through the
//! [`Overlays`] handle.
//!
//! Wrap the window content in [`OverlayHost`] once; it provides the
//! handle and paints the scrim, dialog and toast on a top overlay level.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::prelude::*;
use freya_core::current_context::CurrentContext;

use crate::component::ComponentName;
use crate::desktop::menu::{DeskMenuLayer, DeskMenuOpen, DeskNav};
use crate::desktop::{AnchorRect, DeskMenu, DeskMenuAt, TooltipBubble};
use crate::focus::owner::{OverlayPhase, Restore, keeps_focus, restore_on_close};
use crate::motion::use_presence;
use crate::nav::try_router;
use crate::shell::banner::{Banner, BannerKind};
use crate::shell::dialog::{Dialog, DialogLayer};
use crate::shell::hide_clock::HideClock;
use crate::shell::menu::{Menu, MenuItem, MenuLayer, MenuNav};
use crate::shell::panel::{PanelTrigger, use_sheet_pull};
use crate::style::*;
use crate::surface::use_tokens;

/// A queued toast: a [`Banner`] that floats. It takes the banner's builders
/// (kind, title, icon, actions) and adds the part that makes it float: the
/// time it stays up. The pill, its colours and its buttons are the banner's,
/// drawn by one code path for an inline banner and a toast alike.
#[derive(Clone, PartialEq)]
pub struct Toast {
    banner: Banner,
    timeout: Option<Duration>,
}

impl Toast {
    /// A neutral toast with `text`: the dark floating pill.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            banner: Banner::new(text).kind(BannerKind::Neutral).floating(),
            timeout: None,
        }
    }

    pub fn kind(mut self, kind: BannerKind) -> Self {
        self.banner = self.banner.kind(kind);
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.banner = self.banner.title(title);
        self
    }

    pub fn icon(mut self, icon: crate::icons::Icon) -> Self {
        self.banner = self.banner.icon(icon);
        self
    }

    pub fn without_icon(mut self) -> Self {
        self.banner = self.banner.without_icon();
        self
    }

    /// A button such as "Undo"; pressing it also dismisses the toast.
    pub fn action(
        mut self,
        label: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) -> Self {
        self.banner = self.banner.action(label, on_press);
        self
    }

    /// How long it stays up while nothing holds it: four seconds, six with an
    /// action.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    fn timeout_or_default(&self) -> Duration {
        self.timeout.unwrap_or(if self.banner.action_count() > 0 {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(4)
        })
    }
}

/// The shared handle. Copy it into closures; `show` and `dismiss` work
/// from anywhere below the [`OverlayHost`].
#[derive(Clone, Copy, PartialEq)]
pub struct Overlays {
    dialog: State<Option<Dialog>>,
    dialog_closing: State<bool>,
    menu: State<Option<Menu>>,
    menu_closing: State<bool>,
    /// The focus node of the open menu's panel. The panel takes focus when it
    /// opens; when it closes, focus goes back to the owner only if the panel
    /// still holds it.
    pub(crate) menu_panel: AccessibilityId,
    pub(crate) menu_nav: State<MenuNav>,
    /// The stack entry the open menu was opened on. A menu belongs to that
    /// page, so the window stops drawing it once the page changes.
    menu_page: State<Option<u64>>,
    /// The shell's menu ([`crate::desktop::desk_menu`]) and where its keyboard is.
    desk_menu: State<Option<DeskMenuOpen>>,
    desk_closing: State<bool>,
    /// The shell's hover tooltip ([`crate::desktop::tooltip_bubble`]) and when the last one went.
    desk_tip: State<Option<(AnchorRect, TooltipBubble)>>,
    desk_tip_hid: State<Option<Instant>>,
    pub(crate) desk_nav: State<DeskNav>,
    /// The focus node of the shell's open menu: the opener keeps the keyboard for it.
    pub(crate) desk_panel: AccessibilityId,
    toasts: State<Vec<(u64, Toast)>>,
    toast_closing: State<Option<u64>>,
    next_toast: State<u64>,
    /// Where a docked sidebar sits across the window (start and end x), so
    /// a toast centres on the page beside it, not on the whole window.
    /// `None` when the window shows no docked sidebar.
    sidebar: State<Option<(f32, f32)>>,
    /// The window these overlays are in, so a menu closed by its host (an outside click, which comes from outside any
    /// component) still finds it. `None` when made outside a window.
    window: Option<u64>,
}

impl Overlays {
    /// Overlay state owned by `scope`, so a popup's overlays outlive the
    /// component that opened it and go when the popup is removed.
    pub(crate) fn in_scope(scope: ScopeId) -> Self {
        Self {
            dialog: State::create_in_scope(None, scope),
            dialog_closing: State::create_in_scope(false, scope),
            menu: State::create_in_scope(None, scope),
            menu_closing: State::create_in_scope(false, scope),
            menu_panel: AccessibilityId::new_unique(),
            menu_nav: State::create_in_scope(MenuNav::default(), scope),
            menu_page: State::create_in_scope(None, scope),
            desk_menu: State::create_in_scope(None, scope),
            desk_closing: State::create_in_scope(false, scope),
            desk_tip: State::create_in_scope(None, scope),
            desk_tip_hid: State::create_in_scope(None, scope),
            desk_nav: State::create_in_scope(DeskNav::default(), scope),
            desk_panel: AccessibilityId::new_unique(),
            toasts: State::create_in_scope(Vec::new(), scope),
            toast_closing: State::create_in_scope(None, scope),
            next_toast: State::create_in_scope(0, scope),
            sidebar: State::create_in_scope(None, scope),
            window: CurrentContext::try_with(|_| try_consume_root_context::<CurrentWindowId>())
                .flatten()
                .map(|id| id.0),
        }
    }

    /// Tells the overlays where the window's docked sidebar is (its start and
    /// end x, in window pixels), or that there is none. A toast then centres
    /// on the content beside it. The split view's sidebar calls this.
    pub(crate) fn set_sidebar(mut self, span: Option<(f32, f32)>) {
        if *self.sidebar.peek() != span {
            self.sidebar.set(span);
        }
    }

    /// Open `dialog`, replacing any dialog already open.
    pub fn show_dialog(mut self, dialog: Dialog) {
        self.dialog_closing.set(false);
        self.dialog.set(Some(dialog));
    }

    /// The `closing` flag of the open dialog: true while it fades out. A focus
    /// scope in the dialog reads it to tell its own close from focus an app
    /// moved afterwards.
    pub(crate) fn dialog_closing_state(self) -> State<bool> {
        self.dialog_closing
    }

    /// Whether a dialog is open or fading out. A component that floats its
    /// own card over the page, such as a hover card, stays hidden meanwhile.
    pub fn dialog_open(self) -> bool {
        self.dialog.read().is_some()
    }

    /// Whether a menu is open or fading out. A hover tooltip stays hidden
    /// meanwhile, so it never covers the menu.
    pub(crate) fn menu_open(self) -> bool {
        self.menu.read().is_some() || self.desk_menu.read().is_some()
    }

    /// Whether a dialog or a menu is there (fading out included) that takes the keyboard: the shell's menu does not when it is
    /// [passive](DeskMenu::passive).
    fn takes_keyboard(self) -> bool {
        self.dialog.read().is_some()
            || self.menu.read().is_some()
            || matches!(&*self.desk_menu.read(), Some(open) if !open.menu.passive)
    }

    /// Whether a dialog, a menu or the shell's menu is up and not closing: false from the moment one starts to fade out (a
    /// dismissal, Escape, a chosen row), when [`dialog_open`](Self::dialog_open) and the others still say it is there.
    pub(crate) fn showing(self) -> bool {
        (self.dialog.read().is_some() && !*self.dialog_closing.read())
            || (self.menu.read().is_some() && !*self.menu_closing.read())
            || (self.desk_menu.read().is_some() && !*self.desk_closing.read())
    }

    /// Close the open dialog. It animates out before it leaves the window.
    pub fn dismiss_dialog(mut self) {
        if self.dialog.read().is_some() && !*self.dialog_closing.read() {
            self.dialog_closing.set(true);
        }
    }

    /// Whether the open dialog is fading out. Its responses have run by then.
    pub(crate) fn dialog_closing(self) -> bool {
        *self.dialog_closing.peek()
    }

    pub(crate) fn finish_dialog(mut self) {
        if *self.dialog_closing.read() {
            let closed = self
                .dialog
                .peek()
                .as_ref()
                .and_then(|dialog| dialog.on_closed.clone());
            self.dialog.set(None);
            self.dialog_closing.set(false);
            if let Some(closed) = closed {
                closed.call(());
            }
        }
    }

    /// Open a menu of `items` at `at`, a point in window coordinates. The
    /// menu closes when an item is picked, on Escape, or on a press outside it.
    pub fn show_menu(self, at: (f32, f32), items: Vec<MenuItem>) {
        self.show_menu_from(None, PanelTrigger::Pointer(at), items, false);
    }

    /// Open a menu of `items` against `trigger`, owned by the control `owner`.
    /// A menu opened from the keyboard highlights its first item. When the menu
    /// closes, focus returns to `owner` if the menu still holds it.
    pub(crate) fn show_menu_from(
        mut self,
        owner: Option<AccessibilityId>,
        trigger: PanelTrigger,
        items: Vec<MenuItem>,
        keyboard: bool,
    ) {
        self.menu_closing.set(false);
        self.menu_page
            .set(try_router().map(|router| router.current_id()));
        self.menu_nav.set(MenuNav::new(owner, &items, keyboard));
        self.menu.set(Some(Menu { trigger, items }));
    }

    /// Opens the shell's `menu` at `at`, a point or a rectangle in this window's coordinates (see
    /// [`DeskMenuAt`]). It closes when a row is chosen, on Escape and on a press outside it, and
    /// replaces a menu that is open. Rows light under the pointer and the arrows walk them; the
    /// card is drawn by a popup of the root's backend when it has one.
    pub fn show_desk_menu(mut self, at: DeskMenuAt, menu: DeskMenu) {
        self.desk_closing.set(false);
        self.desk_nav.set(DeskNav::opening(&menu));
        self.desk_menu.set(Some(DeskMenuOpen { at, menu }));
    }

    /// Shows `bubble` under `anchor`, a control's box in this window's coordinates, centred on it, 8 px below it and kept 8 px
    /// from the window's edges. When it shows is the caller's: after 500 ms of rest, or at once when
    /// [`Overlays::desk_tip_warm`] says another has just been up.
    pub fn show_desk_tip(mut self, anchor: AnchorRect, bubble: TooltipBubble) {
        self.desk_tip.set(Some((anchor, bubble)));
    }

    /// Takes the shell's tooltip down and starts the cooldown in which the next opens at once.
    pub fn hide_desk_tip(mut self) {
        if self.desk_tip.peek().is_some() {
            self.desk_tip.set(None);
            self.desk_tip_hid.set(Some(crate::clock::now()));
        }
    }

    /// Whether a tooltip opens at once: one is up, or went within the last second.
    pub fn desk_tip_warm(self) -> bool {
        self.desk_tip.peek().is_some()
            || self.desk_tip_hid.peek().is_some_and(|at| {
                crate::clock::elapsed(at) < Duration::from_millis(Desk::TOOLTIP_COOLDOWN_MS)
            })
    }

    /// Closes the shell's menu: it fades out, then is gone.
    pub fn close_desk_menu(mut self) {
        if self.desk_menu.read().is_some() && !*self.desk_closing.read() {
            self.desk_closing.set(true);
        }
    }

    /// Whether the shell's menu is open or fading out.
    pub fn desk_menu_open(self) -> bool {
        self.desk_menu.read().is_some()
    }

    pub(crate) fn finish_desk_menu(mut self) {
        if !*self.desk_closing.read() {
            return;
        }
        self.desk_menu.set(None);
        self.desk_nav.set(DeskNav::default());
        self.desk_closing.set(false);
    }

    /// Whether the open menu was opened by the control `owner`.
    pub(crate) fn menu_owned_by(self, owner: AccessibilityId) -> bool {
        self.menu.read().is_some() && self.menu_nav.read().owner == Some(owner)
    }

    /// Whether `owner` still counts as focused for the menu it opened: while
    /// the menu is up, and while it closes back to `owner`. See
    /// [`crate::focus::owner`]; controls read this through
    /// [`use_visual_focus`](crate::focus::owner::use_visual_focus).
    pub(crate) fn keeps_focus(self, owner: AccessibilityId) -> bool {
        let phase = if !self.menu_owned_by(owner) {
            OverlayPhase::Closed
        } else if *self.menu_closing.read() {
            OverlayPhase::Closing
        } else {
            OverlayPhase::Open
        };
        let holds = *Platform::get()
            .current_window()
            .focused_accessibility_id
            .read()
            == self.menu_panel;
        keeps_focus(phase, holds)
    }

    /// Close the open menu from the keyboard. Focus returns to the owner when
    /// the menu finishes closing.
    pub(crate) fn dismiss_menu_by_key(self) {
        self.close_menu();
    }

    /// Close the open menu. Focus goes back to its owner at once, if the
    /// menu still holds it, so the owner is really focused again before the
    /// menu has finished fading out; an item that opens a popup or moves
    /// focus afterwards keeps its new focus.
    pub(crate) fn close_menu(mut self) {
        if self.menu.read().is_some() && !*self.menu_closing.read() {
            self.menu_closing.set(true);
            self.restore_focus();
        }
    }

    /// The window these overlays are in: the one they were made in, or the current one.
    fn window(self) -> PlatformWindow {
        self.window
            .and_then(|id| Platform::get().try_window(id))
            .unwrap_or_else(|| Platform::get().current_window())
    }

    /// Gives focus back to the menu's owner when the menu still holds it.
    fn restore_focus(self) {
        let owner = self.menu_nav.peek().owner;
        let window = self.window();
        let holds = *window.focused_accessibility_id.peek() == self.menu_panel;
        if let (Some(owner), Restore::ToOwner) = (owner, restore_on_close(owner.is_some(), holds)) {
            // Not `owner.request_focus()`: that finds the window from the running component, and a menu its host
            // dismisses (an outside click) is closed from outside every component.
            if *window.focused_accessibility_id.peek() != owner {
                window.send(UserEvent::FocusAccessibilityNode(
                    AccessibilityFocusStrategy::Node(owner),
                ));
            }
        }
    }

    /// Remove the menu once it has animated out. Focus has already gone back
    /// to the owner (see [`close_menu`](Self::close_menu)); this covers a
    /// menu whose panel only took focus while it was fading.
    pub(crate) fn finish_menu(mut self) {
        if !*self.menu_closing.read() {
            return;
        }
        self.restore_focus();
        self.menu.set(None);
        self.menu_nav.set(MenuNav::default());
        self.menu_closing.set(false);
    }

    /// Drop the open menu at once, with no exit animation. The window's address
    /// moved on, so the page the menu opened on is gone.
    fn forget_menu(mut self) {
        if self.desk_menu.peek().is_some() {
            self.desk_menu.set(None);
            self.desk_nav.set(DeskNav::default());
            self.desk_closing.set(false);
        }
        if self.menu.peek().is_none() {
            return;
        }
        self.menu.set(None);
        self.menu_nav.set(MenuNav::default());
        self.menu_closing.set(false);
    }

    /// Queue a toast that dismisses itself after four seconds.
    pub fn toast(self, text: impl Into<String>) {
        self.show_toast(Toast::new(text));
    }

    /// Queue a toast with a button, such as "Undo".
    pub fn toast_with_action(
        self,
        text: impl Into<String>,
        label: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) {
        self.show_toast(Toast::new(text).action(label, on_press));
    }

    /// Queue a built [`Toast`]: a kind, a title, several actions. Toasts show
    /// one at a time, in the order they were queued.
    pub fn show_toast(mut self, toast: Toast) {
        let id = *self.next_toast.read();
        self.next_toast.set(id + 1);
        self.toasts.write().push((id, toast));
    }

    /// Start the exit of toast `id`, if it is the one on screen.
    fn dismiss_toast(mut self, id: u64) {
        let on_screen = self
            .toasts
            .read()
            .first()
            .is_some_and(|(first, _)| *first == id);
        if on_screen && self.toast_closing.read().is_none() {
            self.toast_closing.set(Some(id));
        }
    }

    fn finish_toast(mut self, id: u64) {
        if *self.toast_closing.read() == Some(id) {
            self.toasts.write().retain(|(other, _)| *other != id);
            self.toast_closing.set(None);
        }
    }
}

/// The handle provided by the nearest [`OverlayHost`].
pub fn use_overlays() -> Overlays {
    use_consume::<Overlays>()
}

/// A root context a host provides to learn whether a dialog or menu of the window's own is open: `open` while one is there,
/// fading out included (`EmbedRoot::wants_keyboard`), and `showing` while one is up and not closing (`EmbedRoot::menus_open`).
#[derive(Clone)]
pub(crate) struct OverlayProbe {
    pub(crate) open: Rc<std::cell::Cell<bool>>,
    pub(crate) showing: Rc<std::cell::Cell<bool>>,
}

/// Provides [`Overlays`] for the main window and draws its layers over `child`.
#[derive(PartialEq)]
pub struct OverlayHost {
    child: Element,
}

impl OverlayHost {
    pub fn new(child: impl Into<Element>) -> Self {
        Self {
            child: child.into(),
        }
    }
}

impl Component for OverlayHost {
    fn render(&self) -> impl IntoElement {
        // The window host below uses this core too, so the menus and dialogs
        // drawn beside it share the page's focus state.
        let _ = crate::focus::provide_focus_core();
        let announcer = crate::a11y::provide_announcer();
        let scope = current_scope_id();
        let overlays = use_hook(move || Overlays::in_scope(scope));
        use_provide_context(|| overlays);
        // A host that gives the keyboard to a surface only while it needs it asks whether a menu
        // or dialog is open.
        if let Some(OverlayProbe { open, showing }) = try_consume_root_context::<OverlayProbe>() {
            open.set(overlays.takes_keyboard());
            showing.set(overlays.showing());
        }
        // A vetoed pop asks its question through these overlays.
        use_hook(move || {
            if let Some(router) = try_router() {
                router.attach_overlays(overlays);
            }
        });
        // The menu belongs to the window's page. Without a router (a gallery
        // or the inspector) both sides are None and the menu stays.
        let page = use_try_consume::<crate::nav::Router>().map(|router| router.use_current_id());
        use_side_effect_with_deps(&page, move |_| overlays.forget_menu());

        // The window's commands: one router per window answers every
        // shortcut (the palette, the shortcuts sheet, About, Undo and the
        // app's own). A host inside another leaves routing to the outer one.
        let commands = crate::commands::provide_commands();
        let undo = crate::undo::provide_undo();
        let router = crate::commands::use_router(commands, overlays, undo, announcer);
        crate::commands::attach_router(rect().expanded(), commands, overlays, router)
            .child(crate::window::WindowHost::new(self.child.clone()))
            .child(OverlayLayers {
                overlays,
                stack: OverlayStack::Window,
                page,
            })
            .child(crate::a11y::AnnouncerRegion { announcer })
    }
}

/// Where an [`OverlayLayers`] draws. The main window's layers sit on fixed
/// levels above its popups. A popup's layers sit inside its own frame, one
/// overlay step above the panel, so they stay above that popup's content and
/// below the main window's dialog and toasts.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum OverlayStack {
    Window,
    Popup,
}

impl OverlayStack {
    /// The menu's layer. A menu opened from inside a dialog (a zoom menu in
    /// the preview card, a dropdown in a form) must be above that dialog, or
    /// it opens behind the card that owns its button: `over_dialog` says one
    /// is open.
    fn menu_layer(self, over_dialog: bool) -> Layer {
        match self {
            Self::Window if over_dialog => {
                crate::layers::level(crate::layers::LEVEL_MENU_OVER_DIALOG)
            }
            Self::Window => crate::layers::level(crate::layers::LEVEL_MENU),
            Self::Popup => crate::layers::PANEL,
        }
    }

    fn dialog_layer(self) -> Layer {
        match self {
            Self::Window => crate::layers::level(crate::layers::LEVEL_DIALOG),
            Self::Popup => crate::layers::PANEL,
        }
    }

    fn toast_layer(self) -> Layer {
        match self {
            Self::Window => crate::layers::level(crate::layers::LEVEL_TOAST),
            Self::Popup => crate::layers::PANEL,
        }
    }
}

/// Draws the toast, dialog and menu of one [`Overlays`] handle. The main
/// window renders one; each popup renders its own inside its frame.
#[derive(PartialEq)]
pub(crate) struct OverlayLayers {
    pub(crate) overlays: Overlays,
    pub(crate) stack: OverlayStack,
    /// The entry of the window's stack the window's menu must still be on. A
    /// popup has no stack, so its menu is never filtered by it.
    pub(crate) page: Option<u64>,
}

impl Component for OverlayLayers {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let overlays = self.overlays;
        let stack = self.stack;
        let dialog = overlays.dialog.read().clone();
        let over_dialog = dialog.is_some();
        let dialog_closing = *overlays.dialog_closing.read();
        let toast = overlays.toasts.read().first().cloned();
        let toast_closing = *overlays.toast_closing.read();
        let menu = overlays.menu.read().clone().filter(|_| match stack {
            OverlayStack::Window => self.page.is_none() || *overlays.menu_page.read() == self.page,
            OverlayStack::Popup => true,
        });
        let menu_closing = *overlays.menu_closing.read();
        let desk = overlays.desk_menu.read().clone();
        let desk_closing = *overlays.desk_closing.read();
        let tip = overlays.desk_tip.read().clone();

        rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .tw(&tokens, &[w_screen(), h_screen()])
            .maybe_child(toast.map(|(id, toast)| ToastLayer {
                overlays,
                id,
                toast,
                closing: toast_closing == Some(id),
                layer: stack.toast_layer(),
            }))
            .maybe_child(dialog.map(|dialog| DialogLayer {
                overlays,
                dialog,
                closing: dialog_closing,
                layer: stack.dialog_layer(),
            }))
            .maybe_child(menu.map(|menu| MenuLayer {
                overlays,
                menu,
                closing: menu_closing,
                layer: stack.menu_layer(over_dialog),
            }))
            .maybe_child(desk.map(|open| DeskMenuLayer {
                overlays,
                open,
                closing: desk_closing,
                layer: stack.menu_layer(over_dialog),
            }))
            .maybe_child(tip.map(|(anchor, bubble)| DeskTipLayer {
                anchor,
                bubble,
                layer: stack.menu_layer(false),
            }))
    }
}

/// The shell's hover tooltip: the bubble under its control, placed once it has a size (`BarTooltip.qml`).
#[derive(PartialEq)]
struct DeskTipLayer {
    anchor: AnchorRect,
    bubble: TooltipBubble,
    layer: Layer,
}

impl Component for DeskTipLayer {
    fn render(&self) -> impl IntoElement {
        let mut size = use_state(|| None::<(f32, f32)>);
        let surface = crate::surface::window_size();
        let (x, y) = size().map_or((0.0, 0.0), |size| {
            self.anchor
                .tooltip_position(size, (surface.width, surface.height))
        });
        rect()
            .position(Position::new_absolute().top(y).left(x))
            .layer(self.layer)
            .opacity(if size().is_some() { 1.0 } else { 0.0 })
            .on_sized(move |event: Event<SizedEventData>| {
                size.set_if_modified(Some((event.area.width(), event.area.height())));
            })
            .child(self.bubble.clone())
    }
}

/// How far a finger drags a toast sideways before letting go dismisses it.
const SWIPE_DISMISS: f32 = 72.0;
/// The sideways drag at which a toast has faded out completely.
const SWIPE_FADE: f32 = 160.0;
/// How often a toast's timer looks at whether it is held.
const TOAST_TICK: Duration = Duration::from_millis(100);

/// The hide clock of one toast, shared by its handlers and its timer task.
type SharedClock = Rc<RefCell<HideClock>>;

/// The floating shell of a toast: places the [`Banner`] it holds at the
/// bottom of the window above the content, slides and fades it in and out,
/// runs its [`HideClock`] and dismisses it on a sideways swipe. It draws
/// nothing of its own: the pill is the banner.
///
/// The clock is held while the pointer is anywhere over the toast (the shell
/// listens for the pointer over its whole box, not only where nothing else
/// listens: the action and dismiss buttons are inside it and take nothing
/// away), while a finger is down on it and while one of its buttons has
/// keyboard focus. When the last of those lets go the full delay starts again.
#[derive(PartialEq)]
struct ToastLayer {
    overlays: Overlays,
    id: u64,
    toast: Toast,
    closing: bool,
    layer: Layer,
}

impl Component for ToastLayer {
    fn render_key(&self) -> DiffKey {
        DiffKey::U64(self.id)
    }

    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let overlays = self.overlays;
        let id = self.id;
        let timeout = self.toast.timeout_or_default();
        let clock: SharedClock = use_hook(move || Rc::new(RefCell::new(HideClock::new(timeout))));
        // Where a finger went down, and how far it has dragged since.
        let mut grab = use_state(|| None::<f32>);
        let mut pull = use_state(|| 0.0_f32);
        // One id per action and one for the dismiss cross.
        let buttons = self.toast.banner.action_count() + 1;
        let button_ids = use_hook(move || {
            (0..buttons)
                .map(|_| AccessibilityId::new_unique())
                .collect::<Vec<_>>()
        });
        let progress = use_presence(!self.closing, tokens.motion(140), move || {
            overlays.finish_toast(id)
        });
        let dx = use_sheet_pull(pull, grab().is_some(), tokens.motion(140));
        let focused = Platform::get().current_window().focused_accessibility_id;
        // Each toast that takes over the layer gets its own timer. It counts
        // down only while nothing holds the toast, and the clock says when.
        let timer_ids = button_ids.clone();
        let timer_clock = clock.clone();
        // The delay runs on the app's animation clock, as every motion and a
        // drag's settle do, so a test that slows the clock to hold a scene
        // still, or speeds it to get through a delay, does so for the toast too.
        let animation_clock = use_hook(AnimationClock::get);
        use_side_effect_with_deps(&id, move |&id: &u64| {
            let ids = timer_ids.clone();
            let clock = timer_clock.clone();
            let animation_clock = animation_clock.clone();
            spawn(async move {
                let mut last = crate::clock::now();
                loop {
                    timer(TOAST_TICK).await;
                    let now = crate::clock::now();
                    let elapsed = animation_clock
                        .correct_elapsed_duration(now.saturating_duration_since(last));
                    last = now;
                    let focus_held = ids.contains(&*focused.peek());
                    let reading = try_consume_root_context::<ScreenReader>()
                        .is_some_and(|reader| reader.is_on());
                    let mut clock = clock.borrow_mut();
                    clock.set_focus(focus_held);
                    clock.set_screen_reader(reading);
                    if clock.tick(elapsed) {
                        break;
                    }
                }
                overlays.dismiss_toast(id);
            });
        });
        let dismiss = EventHandler::new(move |_: ()| overlays.dismiss_toast(id));
        let banner = self
            .toast
            .banner
            .clone()
            .after_action(dismiss.clone())
            .dismissible(dismiss)
            .button_ids(button_ids);
        let fade = progress * (1.0 - (dx.abs() / SWIPE_FADE).min(1.0));

        // `offset_y` shifts an element's children, not the element: the toast
        // slides inside a wrapper, so its background moves with its text.
        // A toast centres on the content: beside a docked sidebar, on the
        // page, not over the sidebar's edge.
        let screen = crate::surface::window_size().width;
        let (start, end) = content_span(*overlays.sidebar.read(), screen);
        rect()
            .position(
                Position::new_absolute()
                    .bottom(S6.px() + Dim::SafeBottom.px())
                    .left(start),
            )
            .layer(self.layer)
            .width(Size::px((end - start).max(0.0)))
            .tw(&tokens, &[flex_col(), items(Align::Center)])
            .child(
                rect()
                    .component("Toast")
                    .offset_y(S2.px() * (1.0 - progress))
                    .offset_x(dx)
                    .opacity(fade)
                    // Over and out, not enter and leave: those two belong to
                    // the deepest element that listens, so the pointer on the
                    // toast's own button would count as having left it.
                    .on_pointer_over({
                        let clock = clock.clone();
                        move |event: Event<PointerEventData>| {
                            // A finger holds the toast while it is down (below);
                            // it has no pointer that rests there afterwards.
                            if !matches!(event.data(), PointerEventData::Touch(_)) {
                                clock.borrow_mut().set_pointer(true);
                            }
                        }
                    })
                    .on_pointer_out({
                        let clock = clock.clone();
                        move |_| clock.borrow_mut().set_pointer(false)
                    })
                    .on_pointer_down({
                        let clock = clock.clone();
                        move |event: Event<PointerEventData>| {
                            if matches!(event.data(), PointerEventData::Touch(_)) {
                                pull.set(0.0);
                                grab.set(Some(event.global_location().x as f32));
                                clock.borrow_mut().set_touch(true);
                            }
                        }
                    })
                    .on_global_pointer_move(move |event: Event<PointerEventData>| {
                        if let Some(start) = *grab.peek() {
                            pull.set(event.global_location().x as f32 - start);
                        }
                    })
                    .on_global_pointer_up({
                        let clock = clock.clone();
                        move |_| {
                            if grab.peek().is_none() {
                                return;
                            }
                            grab.set(None);
                            clock.borrow_mut().set_touch(false);
                            // A long enough swipe dismisses and leaves the toast
                            // where the finger let go; a short one springs back.
                            if pull.peek().abs() >= SWIPE_DISMISS {
                                overlays.dismiss_toast(id);
                            } else {
                                pull.set(0.0);
                            }
                        }
                    })
                    .child(banner),
            )
    }
}

/// The part of a window `screen` px wide that a toast centres on: all of it,
/// or the side a docked sidebar (`sidebar`, its start and end x) leaves,
/// whichever edge the sidebar is on.
fn content_span(sidebar: Option<(f32, f32)>, screen: f32) -> (f32, f32) {
    match sidebar {
        Some((start, end)) if end > start && end - start < screen => {
            if start <= screen - end {
                (end, screen)
            } else {
                (0.0, start)
            }
        }
        _ => (0.0, screen),
    }
}

#[cfg(test)]
mod toast_span_tests {
    use super::content_span;

    #[test]
    fn a_toast_centres_on_the_page_beside_a_docked_sidebar() {
        // No sidebar: the whole window.
        assert_eq!(content_span(None, 1000.0), (0.0, 1000.0));
        // A sidebar at the start: the page after it.
        assert_eq!(content_span(Some((0.0, 280.0)), 1000.0), (280.0, 1000.0));
        // Right to left, the sidebar at the end: the page before it.
        assert_eq!(content_span(Some((720.0, 1000.0)), 1000.0), (0.0, 720.0));
        // A sidebar that fills the window (a phone's page list): the window.
        assert_eq!(content_span(Some((0.0, 1000.0)), 1000.0), (0.0, 1000.0));
    }
}
