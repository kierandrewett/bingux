//! The switcher: a session over the windows and the strip that shows it.
//!
//! The keys ([`crate::chords`]) say what they did; this file turns that into a [`Session`] and, once the strip
//! is due, a card of the host (a popup) over an outside-click catcher, with a live picture of each window in it
//! ([`bingux_shell_host::WindowView`]). Everything the compositor is asked goes through [`Desktop`], so the contract tests run
//! the same code against a fake.
//!
//! What it keeps from `WindowSwitcher.qml`: the strip is on the focused window's output and centred on it; it appears at once
//! (or after `showDelay`, so a quick tap switches with no strip) and fades out over 100 ms; Return, a click on a card or the
//! release of the held modifier uses the choice, Escape or a click anywhere else changes nothing; a window that closes while the
//! strip is up leaves it and the choice stays on its own window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use bingux_shell_host::embed::{EmbedContent, chrome_look};
use bingux_shell_host::{
    Content, Curve, Handle, Hooks, Look, Nid, PopupId, PopupMotion, PopupSpec, Rect, Waker,
    WindowView,
};
use bingux_ui::desktop::{
    PopupChrome, SwitcherCard, desktop_scope, flat_desktop_scope, switcher_layout, window_switcher,
};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{IntoElement, State, WritableUtils};
use bingux_ui::theme::Tokens;

use crate::apps::{Apps, GENERIC_ICON};
use crate::badges::{Badges, identities};
use crate::desktop::{Desktop, OutputRect};
use crate::model::{Session, Window, after_switch};
use crate::prefs::Prefs;

/// How long the strip takes to fade out (`WindowSwitcher.qml:107`).
const CLOSE_SECONDS: f64 = 0.1;

/// The corner radius of a picture's frame, `Theme.barControlRadius` (`WindowSwitcher.qml:635`).
const PICTURE_RADIUS: f64 = 5.0;

/// What the strip's root draws.
#[derive(Clone, PartialEq)]
pub struct StripView {
    pub cards: Vec<SwitcherCard>,
    pub layout: bingux_ui::desktop::SwitcherLayout,
    pub selected: usize,
    pub animated: bool,
    pub flat: bool,
}

impl Default for StripView {
    fn default() -> Self {
        Self {
            cards: Vec::new(),
            layout: switcher_layout(&[], None),
            selected: 0,
            animated: false,
            flat: false,
        }
    }
}

/// What the plugin knows of the world around the session.
pub struct Wiring {
    pub desktop: Rc<dyn Desktop>,
    pub handle: Handle,
    pub waker: Waker,
    pub apps: Rc<Apps>,
    /// What the badges on the cards are drawn from.
    pub badges: Rc<Badges>,
    /// Tells the key plugin the switcher is over.
    pub announce_end: Box<dyn Fn()>,
    /// Tells the other plugins the strip is up (`true`) or gone (`false`): they put their own popups away.
    pub panel: Box<dyn Fn(bool)>,
    /// The `BINGUX_REDUCED_MOTION` setting.
    pub reduced_motion: bool,
}

struct Open {
    session: Session,
    output: OutputRect,
    popup: Option<PopupId>,
    /// Bumped each time a session starts: a show timer of an older one does nothing.
    generation: u64,
    /// The pictures and place the shown strip was last given: a refresh that changes neither leaves the strip alone, so a window
    /// resizing does not make its pictures again on every step.
    placed: Option<(Vec<WindowView>, Rect)>,
}

/// The switcher.
pub struct Switcher {
    wiring: Wiring,
    view: State<StripView>,
    content: Rc<RefCell<EmbedContent>>,
    state: RefCell<Option<Open>>,
    prefs: RefCell<Prefs>,
    generation: Cell<u64>,
    /// The number of the strip that owns the shared root: the newest one made.
    owner: Rc<Cell<u64>>,
    /// The window the switcher last focused, and when, until the compositor's history shows it first and focused.
    switched: Cell<Option<(u64, std::time::Instant)>>,
    /// How many strips have been shown and are not gone yet (the open one and those fading out).
    strips_up: Cell<u32>,
}

/// How long a switch is trusted before the compositor's history shows it.
const SWITCH_TRUST: std::time::Duration = std::time::Duration::from_millis(1500);

/// The strip's content: one root, shared by every strip, so a second Alt+Tab finds its tree laid out and its text shaped.
///
/// A strip that is still fading out when the next one opens shares the root with it, and a root has one frame to give: whichever
/// pane asked first would take what changed and leave the other's buffer stale or empty. So the newest strip owns the root; an
/// older one keeps the picture it last painted and fades out with it.
struct Shared {
    root: Rc<RefCell<EmbedContent>>,
    /// The number of the strip that owns the root now.
    owner: Rc<Cell<u64>>,
    /// This strip's number.
    mine: u64,
}

impl Shared {
    fn owns(&self) -> bool {
        self.owner.get() == self.mine
    }
}

impl Content for Shared {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &bingux_shell_host::Caps) {
        if self.owns() {
            self.root.borrow_mut().resize(width, height, scale, caps);
        }
    }

    fn input(&mut self, input: &bingux_shell_host::Input) {
        if self.owns() {
            self.root.borrow_mut().input(input);
        }
    }

    fn tick(&mut self, now: std::time::Instant) {
        if self.owns() {
            self.root.borrow_mut().tick(now);
        }
    }

    fn next_frame_due(&self) -> Option<std::time::Instant> {
        self.owns()
            .then(|| self.root.borrow().next_frame_due())
            .flatten()
    }

    fn render(&mut self, frame: &mut bingux_shell_host::Frame) -> bingux_shell_host::Damage {
        if self.owns() {
            self.root.borrow_mut().render(frame)
        } else {
            bingux_shell_host::Damage::none()
        }
    }

    fn attached(&mut self, attach: &bingux_shell_host::Attach) {
        if self.owns() {
            self.root.borrow_mut().attached(attach);
        }
    }

    fn set_waker(&mut self, waker: Waker) {
        if self.owns() {
            self.root.borrow_mut().set_waker(waker);
        }
    }

    fn label(&self) -> String {
        "window switcher".to_owned()
    }
}

impl Drop for Shared {
    /// The strip's node goes with its popup: the root stays for the next one, and has no node to keep a look on until then. A strip
    /// that was replaced leaves the newer one's node alone.
    fn drop(&mut self) {
        if self.owns() {
            self.root.borrow_mut().detach();
        }
    }
}

/// The strip's node effects in the scheme and accent of `appearance`, in the palette the renderer allows: the overlay chrome of the
/// QML's switcher (`WindowSwitcher.qml:523-541`).
fn strip_look(appearance: &Appearance, caps: &bingux_shell_host::Caps) -> Look {
    let tokens = Tokens::new(
        bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue"),
        appearance.scheme,
        false,
    );
    let tokens = if caps.program {
        tokens
    } else {
        tokens.flat_desktop()
    };
    chrome_look(&PopupChrome::overlay(&tokens))
}

impl Switcher {
    /// A switcher that draws with `wiring`. Makes the strip's root now, which waits a moment for the fonts.
    pub fn new(wiring: Wiring, pick: Rc<dyn Fn(usize)>) -> Rc<Self> {
        let view = State::create_global(StripView::default());
        let app_view = view;
        let mut content = EmbedContent::new(
            move || {
                let view = app_view.read().clone();
                let strip = window_switcher(view.cards, view.layout, view.selected)
                    .animated(view.animated)
                    .on_pick({
                        let pick = Rc::clone(&pick);
                        move |index: usize| pick(index)
                    });
                if view.flat {
                    flat_desktop_scope(strip.into_element()).into_element()
                } else {
                    desktop_scope(strip.into_element()).into_element()
                }
            },
            (1.0, 1.0),
            1.0,
            Appearance::default(),
        );
        content.follow_look(strip_look);
        Rc::new(Self {
            wiring,
            view,
            content: Rc::new(RefCell::new(content)),
            state: RefCell::new(None),
            prefs: RefCell::new(Prefs::default()),
            generation: Cell::new(0),
            owner: Rc::new(Cell::new(0)),
            switched: Cell::new(None),
            strips_up: Cell::new(0),
        })
    }

    /// The preferences changed.
    pub fn set_prefs(self: &Rc<Self>, prefs: Prefs) {
        let changed = *self.prefs.borrow() != prefs;
        *self.prefs.borrow_mut() = prefs;
        if changed {
            // A valid change cancels an open session (`WindowSwitcher.qml:459-460`).
            self.close();
        }
    }

    /// The preferences now.
    pub fn prefs(&self) -> Prefs {
        *self.prefs.borrow()
    }

    /// Whether a session is open.
    pub fn is_active(&self) -> bool {
        self.state.borrow().is_some()
    }

    /// Whether the strip is up.
    pub fn is_shown(&self) -> bool {
        self.state
            .borrow()
            .as_ref()
            .is_some_and(|open| open.popup.is_some())
    }

    /// The chosen window's id, when a session is open.
    pub fn selected(&self) -> Option<u64> {
        self.state
            .borrow()
            .as_ref()
            .and_then(|open| open.session.selected_window().map(|window| window.id))
    }

    /// A chord went down or Left or Right was pressed: opens a session, or moves the choice.
    pub fn step(self: &Rc<Self>, backwards: bool) {
        if !self.prefs.borrow().enabled {
            (self.wiring.announce_end)();
            return;
        }
        let opening = self.state.borrow().is_none();
        if opening {
            self.begin(backwards);
            return;
        }
        if let Some(open) = self.state.borrow_mut().as_mut() {
            open.session.step(backwards);
        }
        self.select_changed();
    }

    /// The windows by use, with the window just switched to first while the compositor has not yet said so.
    fn used_history(&self) -> Vec<Window> {
        let switched = self
            .switched
            .get()
            .filter(|(_, at)| at.elapsed() < SWITCH_TRUST)
            .map(|(id, _)| id);
        let (history, keep) = after_switch(self.wiring.desktop.history(), switched);
        if !keep {
            self.switched.set(None);
        }
        history
    }

    fn begin(self: &Rc<Self>, backwards: bool) {
        let history = self.used_history();
        let Some(session) = Session::start(history, backwards) else {
            (self.wiring.announce_end)();
            return;
        };
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let output = self.wiring.desktop.output_of_focused();
        *self.state.borrow_mut() = Some(Open {
            session,
            output,
            popup: None,
            generation,
            placed: None,
        });
        let delay = self.prefs.borrow().show_delay_ms;
        if delay == 0 {
            self.show();
        } else {
            let this = Rc::clone(self);
            self.wiring.desktop.after(
                delay,
                Box::new(move || {
                    let still =
                        this.state.borrow().as_ref().is_some_and(|open| {
                            open.generation == generation && open.popup.is_none()
                        });
                    if still {
                        this.show();
                    }
                }),
            );
        }
    }

    /// The strip for the session: the cards, their layout and the places of the pictures.
    fn strip(&self, open: &Open) -> (StripView, Vec<WindowView>, Rect) {
        let caps = self.wiring.handle.caps();
        let flat = !caps.program;
        let reduced = self.wiring.reduced_motion || caps.reduced_motion || flat;
        let windows = open.session.windows();
        let sizes: Vec<(f32, f32)> = windows.iter().map(|window| window.size).collect();
        let layout = switcher_layout(&sizes, Some(open.output.width as f32));
        let mut views = Vec::new();
        let cards = windows
            .iter()
            .enumerate()
            .map(|(index, window)| {
                let place = layout.cards[index].preview_in_strip();
                let has_size = window.size.0 > 0.0 && window.size.1 > 0.0;
                if has_size {
                    views.push(WindowView {
                        window: Nid(window.id),
                        size: (f64::from(window.size.0), f64::from(window.size.1)),
                        rect: Rect::new(
                            f64::from(place.x),
                            f64::from(place.y),
                            f64::from(place.width),
                            f64::from(place.height),
                        ),
                        radius: PICTURE_RADIUS,
                    });
                }
                self.card_of(window, !has_size, !flat)
            })
            .collect();
        let (width, height) = layout.size();
        let rect = Rect::new(
            (open.output.x + (open.output.width - f64::from(width)) / 2.0).round(),
            (open.output.y + (open.output.height - f64::from(height)) / 2.0).round(),
            f64::from(width),
            f64::from(height),
        );
        let view = StripView {
            cards,
            layout,
            selected: open.session.selected(),
            animated: !reduced,
            flat,
        };
        (view, views, rect)
    }

    fn card_of(&self, window: &Window, placeholder: bool, effects: bool) -> SwitcherCard {
        let info = self.wiring.apps.get(&window.app_id);
        let names = identities(&window.app_id, info.as_ref());
        let entry_name = info.as_ref().map_or("", |info| info.name.as_str());
        let audio = self.wiring.badges.playing(&names, entry_name);
        let notifications = self.wiring.badges.notifications(&names, entry_name);
        let name = info
            .as_ref()
            .map(|info| info.name.clone())
            .filter(|name| !name.is_empty())
            .or_else(|| (!window.title.is_empty()).then(|| window.title.clone()))
            .unwrap_or_else(|| "Window".to_owned());
        let title = if window.title.is_empty() {
            name
        } else {
            window.title.clone()
        };
        let icon = info.map_or_else(|| GENERIC_ICON.to_owned(), |info| info.icon);
        // The sound badge is in the colour of the icon, which is read on a worker: it is started when the card is known, as the dock
        // does for its tiles, so the palette is there when the strip is drawn and no draw has the desktop's accent in its place.
        bingux_ui::desktop::prefetch_icon_accent(&icon);
        let mut card = SwitcherCard::new(title, icon);
        card.placeholder = placeholder;
        card.audio = audio;
        card.notifications = notifications;
        card.effects = effects;
        card
    }

    /// The content of a new strip: it owns the shared root from now on, and every older strip leaves it alone.
    fn strip_content(&self) -> Box<dyn Content> {
        let mine = self.owner.get() + 1;
        self.owner.set(mine);
        Box::new(Shared {
            root: Rc::clone(&self.content),
            owner: Rc::clone(&self.owner),
            mine,
        })
    }

    /// Makes the strip appear.
    fn show(self: &Rc<Self>) {
        let (view, views, rect, reduced) = {
            let state = self.state.borrow();
            let Some(open) = state.as_ref() else {
                return;
            };
            let (view, views, rect) = self.strip(open);
            let reduced = !view.animated;
            (view, views, rect, reduced)
        };
        self.put(view);
        let mut spec = PopupSpec::new("bingux-switcher", rect, (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.look = self.content.borrow_mut().look(&self.wiring.handle.caps());
        // The strip is whole the moment it shows and fades out over 100 ms; the keys come from the key plugin, not the seat.
        spec.motion = Some(PopupMotion {
            seconds: 0.0,
            curve: Curve::OutCubic,
            slide: 0.0,
            close: Some((if reduced { 0.0 } else { CLOSE_SECONDS }, Curve::OutCubic)),
        });
        spec.keyboard = false;
        spec.close_on_escape = false;
        // A press outside closes it, as `ShellPopup.qml:177-181` does.
        spec.dismiss_on_press = true;
        // The compositor draws a window in one view at a time: while an older strip still fades with its pictures, this one
        // comes without them and takes them when the older one is gone (`on_close` below).
        let views = if self.strips_up.get() > 0 {
            Vec::new()
        } else {
            views
        };
        self.strips_up.set(self.strips_up.get() + 1);
        let placed = (views.clone(), rect);
        spec.views = views;
        let this = Rc::clone(self);
        let gone = Rc::clone(self);
        spec.hooks = Hooks {
            on_dismiss: Some(Rc::new(move || this.dismissed())),
            on_close: Some(Rc::new(move || {
                gone.strips_up.set(gone.strips_up.get().saturating_sub(1));
                if gone.strips_up.get() == 1 {
                    gone.refresh();
                }
            })),
            ..Hooks::default()
        };
        let id = self.wiring.handle.open_popup(spec, self.strip_content());
        if let Some(open) = self.state.borrow_mut().as_mut() {
            open.popup = Some(id);
            open.placed = Some(placed);
        }
        self.wiring.waker.wake();
        (self.wiring.panel)(true);
    }

    /// Writes what the strip draws. `State` is a handle that copies, so a shared reference can write through it.
    fn put(&self, view: StripView) {
        let mut state = self.view;
        state.set(view);
    }

    fn select_changed(&self) {
        let state = self.state.borrow();
        let Some(open) = state.as_ref() else {
            return;
        };
        if open.popup.is_some() {
            let mut view = self.view.read().clone();
            view.selected = open.session.selected();
            self.put(view);
            self.wiring.waker.wake();
        }
    }

    /// The window list changed: drops windows that closed and lays the strip out again.
    pub fn refresh(self: &Rc<Self>) {
        if !self.is_active() {
            return;
        }
        let live = self.wiring.desktop.history();
        let (any, shown) = {
            let mut state = self.state.borrow_mut();
            let Some(open) = state.as_mut() else {
                return;
            };
            (open.session.refresh(&live), open.popup.is_some())
        };
        if !any {
            self.close();
            return;
        }
        if !shown {
            return;
        }
        let (view, views, rect, popup, moved) = {
            let mut state = self.state.borrow_mut();
            let Some(open) = state.as_mut() else {
                return;
            };
            let (view, views, rect) = self.strip(open);
            let moved = open.placed.as_ref() != Some(&(views.clone(), rect));
            if moved {
                open.placed = Some((views.clone(), rect));
            }
            (view, views, rect, open.popup, moved)
        };
        let Some(popup) = popup else {
            return;
        };
        let handle = &self.wiring.handle;
        // The pictures are made again only when they or the strip's place changed: a new title is a change of the cards alone.
        if moved {
            handle.resize_popup(popup, (rect.width, rect.height));
            handle.set_popup_number(popup, "x", rect.x);
            handle.set_popup_number(popup, "y", rect.y);
            handle.set_popup_views(popup, views);
        }
        let cards_changed = *self.view.read() != view;
        if cards_changed {
            self.put(view);
        }
        if moved || cards_changed {
            self.wiring.waker.wake();
        }
    }

    /// The held modifier was let go, or Return: uses the choice.
    pub fn commit(self: &Rc<Self>) {
        let target = self.selected();
        self.close();
        if let Some(id) = target
            && self.wiring.desktop.alive(id)
        {
            self.wiring.desktop.switch_to(id);
            self.switched.set(Some((id, std::time::Instant::now())));
        }
    }

    /// Escape.
    pub fn cancel(self: &Rc<Self>) {
        self.close();
    }

    /// A card was pressed: chooses it and uses it.
    pub fn pick(self: &Rc<Self>, index: usize) {
        if let Some(open) = self.state.borrow_mut().as_mut() {
            open.session.select(index);
        }
        self.commit();
    }

    /// A press anywhere else on the output.
    fn dismissed(self: &Rc<Self>) {
        // The host closes the popup itself.
        let was_shown = self
            .state
            .borrow_mut()
            .as_mut()
            .is_some_and(|open| open.popup.take().is_some());
        if was_shown {
            (self.wiring.panel)(false);
        }
        self.close();
    }

    /// Ends the session: the strip goes (it fades) and the key plugin stops taking keys.
    pub fn close(&self) {
        let open = self.state.borrow_mut().take();
        let Some(open) = open else {
            return;
        };
        if let Some(popup) = open.popup {
            self.wiring.handle.close_popup(popup);
            self.wiring.waker.wake();
            (self.wiring.panel)(false);
        }
        (self.wiring.announce_end)();
    }

    /// Asks for the application of every window: its name, and its icon found for the cards. Called as windows come and change
    /// their application, so a strip finds each card's application known and does not wait for the lookup it asks for itself.
    pub fn prefetch(&self) {
        for window in self.wiring.desktop.history() {
            self.prefetch_app(&window.app_id);
        }
    }

    /// Asks for one application, as a window's event named it: no window list is read.
    pub fn prefetch_app(&self, app_id: &str) {
        if !app_id.is_empty() {
            self.wiring.apps.get(app_id);
        }
    }

    /// An application's name and icon arrived from the lookup thread. True when it changes what a card shows.
    pub fn learn_app(&self, app_id: String, info: crate::apps::AppInfo) -> bool {
        self.wiring.apps.learn(app_id, info) && self.is_shown()
    }

    /// The playing streams changed: the cards' sound badges follow.
    pub fn streams_changed(self: &Rc<Self>, streams: Vec<crate::badges::Stream>) {
        if self.wiring.badges.set_streams(streams) {
            self.refresh();
        }
    }

    /// The notifications plugin's senders changed: the cards' notification counts follow.
    pub fn notifications_changed(self: &Rc<Self>, senders: Vec<crate::badges::Sender>) {
        if self.wiring.badges.set_notifications(senders) {
            self.refresh();
        }
    }

    /// What `switcher::status` answers: JSON with `active`, `shown`, the chosen window's title and the titles in order.
    pub fn status(&self) -> String {
        let state = self.state.borrow();
        let (selected, windows) = match state.as_ref() {
            Some(open) => (
                open.session
                    .selected_window()
                    .map(|window| window.title.clone()),
                open.session
                    .windows()
                    .iter()
                    .map(|window| window.title.clone())
                    .collect(),
            ),
            None => (None, Vec::new()),
        };
        serde_json::json!({
            "active": state.is_some(),
            "shown": state.as_ref().is_some_and(|open| open.popup.is_some()),
            "selected": selected,
            "windows": windows,
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU: bingux_shell_host::Caps = bingux_shell_host::Caps {
        shadow: true,
        inset_shadow: true,
        border: true,
        background: true,
        program: true,
        reduced_motion: false,
    };

    /// Two strips over one root, the older fading while the newer is shown: only the newer one draws and ticks.
    fn two_strips() -> (Shared, Shared) {
        let root = Rc::new(RefCell::new(EmbedContent::new(
            || {
                use bingux_ui::embed::view::*;
                rect()
                    .expanded()
                    .background(Color::from_rgb(200, 40, 40))
                    .into_element()
            },
            (64.0, 32.0),
            1.0,
            Appearance::default(),
        )));
        let owner = Rc::new(Cell::new(1));
        let older = Shared {
            root: Rc::clone(&root),
            owner: Rc::clone(&owner),
            mine: 1,
        };
        owner.set(2);
        let newer = Shared {
            root,
            owner,
            mine: 2,
        };
        (older, newer)
    }

    #[test]
    fn a_replaced_strip_draws_nothing_and_the_newest_one_draws_whole() {
        let (mut older, mut newer) = two_strips();
        for strip in [&mut older, &mut newer] {
            strip.resize(64.0, 32.0, 1.0, &GPU);
        }
        let mut frame = bingux_shell_host::Frame::new(64, 32);
        assert!(
            older.render(&mut frame).is_empty(),
            "the older strip owes nothing"
        );
        assert!(
            !newer.render(&mut frame).is_empty(),
            "the newest strip draws"
        );
        assert!(
            older.next_frame_due().is_none(),
            "the older strip schedules no frame"
        );
        assert!(!older.owns() && newer.owns());
    }

    /// `WindowSwitcher.qml:521-541`: a `BackgroundEffect` with the strip's radius (`Theme.cardRadius`, 20), the popup shadow and
    /// both outlines.
    #[test]
    fn the_strip_blurs_behind_it_with_the_card_radius_and_a_popup_shadow_on_a_gpu_renderer() {
        let look = strip_look(&Appearance::default(), &GPU);
        assert!(look.blur.is_some());
        assert_eq!(look.radius, 20.0);
        assert_eq!(look.shadows.len(), 3);
        assert_eq!(
            look.borders.len(),
            2,
            "the inner outline and the black stroke outside it"
        );
    }

    /// `PopupShadow.qml` is the same item with the same layers on the strip and on the search card, whatever the card's size, so
    /// the two take the same node shadows: neither surface carries a conversion of its own.
    #[test]
    fn the_strip_has_the_shadow_every_popup_card_has() {
        let tokens = Tokens::new("blue", Appearance::default().scheme, false);
        let card = chrome_look(&PopupChrome::of(&tokens));
        assert_eq!(
            strip_look(&Appearance::default(), &GPU).shadows,
            card.shadows
        );
    }

    #[test]
    fn the_strip_is_flat_on_the_software_renderer() {
        let look = strip_look(&Appearance::default(), &bingux_shell_host::Caps::default());
        assert!(look.blur.is_none());
        assert!(look.shadows.is_empty());
    }
}
