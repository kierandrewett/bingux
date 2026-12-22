//! The dock's menus: the app menu, the folder menu and the window-actions menu, on the desktop menu component.
//!
//! The menu is a bingux-ui menu (`bingux_ui::desktop::desk_menu`): a small root that exists while the menu is open asks for it with
//! `Overlays::show_desk_menu`, and the host's popup backend draws the card as a node of its own over an outside-click catcher, with
//! the keys going to the root. When the menu has closed the root is dropped. A row only records what it asks for; the plugin does
//! it on its next turn, outside any root.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::{
    Attach, Blur, Border, Content, Curve, Frame, Input, Look, Modifiers, PopupMotion, Rgba, Waker,
};
use bingux_ui::desktop::{
    AnchorRect, CardAction, CardData, DeskMenu, DeskMenuAt, DeskMenuItem, MEDIA_HEIGHT,
    MediaAction, MediaView, NOTIFICATION_LIST_MAX, NotificationCard, RowGlyph, desk_menu,
    desk_menu_content, desk_menu_item, desk_menu_section, desk_menu_separator, desk_row_button,
    media_card, notification_card, notification_list, notification_list_height,
};
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandler, EventHandlersExt, IntoElement,
    PointerEventData, State, WritableUtils, rect, use_side_effect_with_deps, use_state,
};
use bingux_ui::embed::{Appearance, PointerButton};
use bingux_ui::prelude::use_overlays;

use crate::effects::{Effect, Intent, Place};
use crate::matching::Card;
use crate::media::Player;
use crate::menus::AppMenu;
use crate::plugin::Plugin;
use crate::windows::{Act, WindowId};

/// How long the opener root outlives its menu: the card fades out while it still reads the root's state.
const LINGER: Duration = Duration::from_millis(500);
/// How long a root is given to open a menu before it is dropped as one that never will.
const GIVE_UP: Duration = Duration::from_secs(3);
/// The opener root's size: it only has to take one press.
const ROOT_SIZE: f32 = 8.0;
/// The app menu is this wide, or the wider one with media or notifications (`DockAppMenu.qml:39`).
const NARROW: f32 = 280.0;
const WIDE: f32 = 320.0;

/// The look of the menu's card (`ShellPopup.qml`, `PanelOutline.qml`): radius 20, a 1 px outline inside the edge, a 1 px black
/// stroke outside it, and the blur behind.
fn card_look() -> Look {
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

/// How the card appears and goes: it fades in over 160 ms and out over 120 ms (`Theme.popupOpenMotion`, `popupCloseMotion`).
fn card_motion() -> PopupMotion {
    PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.12, Curve::OutCubic)),
    }
}

/// What a row asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    Pin(String),
    LaunchNew(String),
    DesktopAction(String, String),
    ActivateWindow(WindowId),
    CloseWindow(WindowId),
    CancelLaunch(String),
    /// The "⋯" of a window row: its menu opens at the button, `at` in global logical pixels.
    WindowActions(WindowId, (f64, f64)),
    OpenFolder(String, Intent),
    Ungroup(String),
    Window(Act),
    /// A button of a player's card, by the player's bus name.
    Media(String, MediaAction),
    /// The close button of a notification's card, by the card's id.
    NoteDismiss(i64),
    /// A click on a notification's card (`default`) or one of its buttons, by the card's id and the button's key.
    NoteInvoke(i64, String),
}

type Queue = Rc<RefCell<Vec<MenuAction>>>;

/// The root that opens the menu: a press on it shows the menu, and a menu that is replaced while it is open is shown again in
/// place, so the card follows the new rows (a dismissed notification's card goes and the menu is that much shorter).
#[derive(Clone)]
struct OpenMenu {
    at: DeskMenuAt,
    menu: State<DeskMenu>,
}

impl PartialEq for OpenMenu {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.menu == other.menu
    }
}

impl Component for OpenMenu {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        let at = self.at;
        let menu = self.menu.read().clone();
        let mut shown = use_state(|| false);
        use_side_effect_with_deps(&menu, move |menu: &DeskMenu| {
            if shown() {
                overlays.show_desk_menu(at, menu.clone());
            }
        });
        let first = menu.clone();
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                shown.set(true);
                overlays.show_desk_menu(at, first.clone());
            })
    }
}

/// A menu that is open.
struct Open {
    root: EmbedContent,
    frame: Frame,
    since: Instant,
    /// A popup of the menu has been seen open.
    seen: bool,
    /// When the last popup was seen to have closed.
    closed: Option<Instant>,
    /// Which tile's app menu it is, so the model hears when it has gone.
    app: bool,
    /// The menu the root shows: replacing it replaces the rows of the open card.
    menu: State<DeskMenu>,
}

/// The dock's menus on one output.
pub struct Menus {
    attach: Attach,
    popups: EmbedPopups,
    waker: Option<Waker>,
    open: Option<Open>,
    queue: Queue,
    output: Place,
    /// The "⋯" of each window row of the app menu that is open, in global logical pixels.
    points: HashMap<WindowId, (f64, f64)>,
    /// Menus that another one replaced: their cards fade out while they still read their root's state, so each root is kept for
    /// [`LINGER`] after it was closed.
    retired: Vec<(Open, Instant)>,
    /// What the player cards of the app menu that is open draw; each card reads its own place.
    media: State<Vec<MediaView>>,
    /// The bus names of the players the cards are of, in the cards' order.
    players: Vec<String>,
    /// The tile and place of the app menu that is open: what it is rebuilt from when what it shows changes.
    app_open: Option<(String, AnchorRect)>,
    /// A player's seek bar is held: its playhead is the person's until they let go (`seek.pressed`).
    scrubbing: bool,
}

impl Menus {
    pub fn new(attach: &Attach, waker: Option<Waker>) -> Self {
        // A menu's position is the output's own logical pixels, whatever the node of the dock is.
        let mut attach = attach.clone();
        attach.origin = (attach.output.x, attach.output.y);
        let popups = EmbedPopups::new(attach.handle.clone(), card_look(), Some(card_motion()));
        if let Some(waker) = &waker {
            popups.set_waker(waker.clone());
        }
        let output = Place {
            x: attach.output.x,
            y: attach.output.y,
            width: attach.output.width,
            height: attach.output.height,
        };
        Self {
            attach,
            popups,
            waker,
            open: None,
            queue: Rc::default(),
            output,
            points: HashMap::new(),
            retired: Vec::new(),
            media: State::create_global(Vec::new()),
            players: Vec::new(),
            app_open: None,
            scrubbing: false,
        }
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.popups.set_waker(waker.clone());
        self.waker = Some(waker);
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// What the rows asked for since the last call.
    pub fn take_actions(&mut self) -> Vec<MenuAction> {
        std::mem::take(&mut *self.queue.borrow_mut())
    }

    fn local(&self, x: f64, y: f64) -> (f32, f32) {
        ((x - self.output.x) as f32, (y - self.output.y) as f32)
    }

    /// A row's action: recorded, and the plugin is asked to carry it out on its next turn.
    fn ask(queue: &Queue) -> impl Fn(MenuAction) + Clone + use<> {
        let queue = Rc::clone(queue);
        move |action| {
            queue.borrow_mut().push(action);
            crate::plugin::menu_acted();
        }
    }

    fn start(&mut self, at: DeskMenuAt, menu: DeskMenu, app: bool, now: Instant) {
        self.retire(now);
        let menu = State::create_global(menu);
        let opener = OpenMenu { at, menu };
        let mut root = EmbedContent::new(
            move || opener.clone(),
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
            seen: false,
            closed: None,
            app,
            menu,
        });
    }

    /// The app menu of a tile, over it.
    pub fn open_app(&mut self, menu: &AppMenu, tile: Place, now: Instant) {
        let (x, y) = self.local(tile.x, tile.y);
        let anchor = AnchorRect {
            x,
            y,
            width: tile.width as f32,
            height: tile.height as f32,
        };
        let list = self.app_list(menu, anchor);
        self.start(DeskMenuAt::Above(anchor), list, true, now);
        self.app_open = Some((menu.group.clone(), anchor));
    }

    /// The rows of the app menu of a tile, as the card shows them over `anchor`.
    fn app_list(&mut self, menu: &AppMenu, anchor: AnchorRect) -> DeskMenu {
        let ask = Self::ask(&self.queue);
        let width = if menu.notifications > 0 || !menu.players.is_empty() || !menu.cards.is_empty()
        {
            WIDE
        } else {
            NARROW
        };
        self.set_media(&menu.players);
        let mut items = self.card_rows(menu, &ask);
        items.extend(app_rows(menu, &ask));
        let list = desk_menu(items)
            .stack()
            .fixed_width(width)
            .output(self.output.width as f32, self.output.height as f32)
            .name("Dock app menu");
        // Where the "⋯" of each window row is, for the menu that button opens: the card sits over the tile, its right edge
        // inside the output, and the buttons are at the row's end.
        let (card_width, card_height) = list.card_size(
            &[],
            None,
            (self.output.width as f32, self.output.height as f32),
        );
        let left = (anchor.x + anchor.width / 2.0 - card_width / 2.0)
            .clamp(8.0, (self.output.width as f32 - 8.0 - card_width).max(8.0));
        let top = (anchor.y - 8.0 - card_height).max(40.0);
        self.points = window_row_tops(menu)
            .into_iter()
            .map(|(id, row)| {
                (
                    id,
                    (
                        self.output.x
                            + f64::from(left + card_width - 8.0 - 4.0 - 28.0 - 8.0 - 14.0),
                        self.output.y + f64::from(top + 8.0 + row + 19.0),
                    ),
                )
            })
            .collect();
        list
    }

    /// The group of the app menu that is open and has not begun to close.
    pub fn open_group(&self) -> Option<&str> {
        self.open
            .as_ref()
            .filter(|open| open.app && open.closed.is_none())?;
        self.app_open.as_ref().map(|(group, _)| group.as_str())
    }

    /// The app menu that is open is shown again with what `menu` holds now: a card that has gone is not there, one that came is,
    /// and the card is as tall as its rows. `menu` is of the same tile.
    pub fn refresh_app(&mut self, menu: &AppMenu) {
        let Some((group, anchor)) = self.app_open.clone() else {
            return;
        };
        let Some(mut state) = self
            .open
            .as_ref()
            .filter(|open| open.app && open.closed.is_none() && group == menu.group)
            .map(|open| open.menu)
        else {
            return;
        };
        let list = self.app_list(menu, anchor);
        state.set(list);
    }

    /// What the player cards draw now.
    pub fn set_media(&mut self, players: &[Player]) {
        self.players = players.iter().map(|player| player.id.clone()).collect();
        let views: Vec<MediaView> = players.iter().map(Player::view).collect();
        let mut media = self.media;
        if *media.peek() != views {
            media.set(views);
        }
    }

    /// How far into the track each player is, by bus name: the playhead of each card that plays.
    pub fn set_positions(&mut self, positions: &[(String, f64)]) {
        let mut views = self.media.peek().clone();
        for (bus, position) in positions {
            let Some(view) = self
                .players
                .iter()
                .position(|id| id == bus)
                .and_then(|index| views.get_mut(index))
            else {
                continue;
            };
            view.position = position.clamp(0.0, view.length.max(0.0));
        }
        let mut media = self.media;
        if *media.peek() != views {
            media.set(views);
        }
    }

    /// The seek bar of a card was taken or let go.
    pub fn set_scrub(&mut self, held: bool) {
        self.scrubbing = held;
    }

    /// Whether the app menu that is open has a player card whose playhead moves: one that plays a track of known length, its
    /// seek bar not held (`MediaControls.qml:140`).
    pub fn playhead_running(&self) -> bool {
        self.shows_media()
            && !self.scrubbing
            && self
                .media
                .peek()
                .iter()
                .any(|view| view.playing && view.length > 0.0)
    }

    /// Whether the app menu that is open has player cards.
    pub fn shows_media(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.app) && !self.players.is_empty()
    }

    /// The cards over the rows of the app menu: each player, then each notification, a separator after each kind
    /// (`DockAppMenu.qml:148-179`).
    fn card_rows(
        &self,
        menu: &AppMenu,
        ask: &(impl Fn(MenuAction) + Clone + 'static),
    ) -> Vec<DeskMenuItem> {
        let mut items = Vec::new();
        for (index, player) in menu.players.iter().enumerate() {
            let (ask, bus) = (ask.clone(), player.id.clone());
            let card = LiveMedia {
                views: self.media,
                index,
                icon: menu.icon.clone(),
                on_action: EventHandler::from(move |action: MediaAction| {
                    ask(MenuAction::Media(bus.clone(), action));
                }),
            };
            items.push(desk_menu_content(card.into_element(), MEDIA_HEIGHT));
        }
        if !menu.players.is_empty() {
            items.push(desk_menu_separator());
        }
        // Each card is as wide as the menu's rows (the card's 8 px inset on both sides), and the list of them is one viewport of at
        // most 320 px that scrolls (`DockNotifications.qml:35`).
        let width = WIDE - 16.0;
        let cards: Vec<(u64, NotificationCard)> = menu
            .cards
            .iter()
            .map(|card| {
                let (id, clickable) = (card.id, card.clickable);
                let (dismiss, invoke, activate) = (ask.clone(), ask.clone(), ask.clone());
                let mut element = notification_card(card_data(card))
                    .in_menu(width)
                    .on_dismiss(move |()| dismiss(MenuAction::NoteDismiss(id)))
                    .on_action(move |key: String| invoke(MenuAction::NoteInvoke(id, key)));
                if clickable {
                    element = element.on_activate(move |()| {
                        activate(MenuAction::NoteInvoke(id, "default".to_owned()));
                    });
                }
                (id.cast_unsigned(), element)
            })
            .collect();
        if !cards.is_empty() {
            let list = notification_list(width, cards);
            let height = list.height();
            items.push(desk_menu_content(list.into_element(), height));
        }
        if !menu.cards.is_empty() {
            items.push(desk_menu_separator());
        }
        items
    }

    /// Where the window menu of a window row opens: at its "⋯".
    pub fn window_point(&self, window: WindowId) -> (f64, f64) {
        self.points.get(&window).copied().unwrap_or((
            self.output.x + self.output.width / 2.0,
            self.output.y + self.output.height / 2.0,
        ))
    }

    /// A folder's menu at a point.
    pub fn open_folder(&mut self, folder: &str, at: (f64, f64), now: Instant) {
        let ask = Self::ask(&self.queue);
        let row = |label: &str, action: MenuAction| {
            let ask = ask.clone();
            desk_menu_item(label, move |()| ask(action.clone()))
        };
        let items = vec![
            row(
                "Open",
                MenuAction::OpenFolder(folder.to_owned(), Intent::Plain),
            ),
            row(
                "Rename",
                MenuAction::OpenFolder(folder.to_owned(), Intent::Rename),
            ),
            row(
                "Change colour",
                MenuAction::OpenFolder(folder.to_owned(), Intent::Colour),
            ),
            desk_menu_separator(),
            row("Ungroup", MenuAction::Ungroup(folder.to_owned())),
        ];
        self.point_menu(items, at, now);
    }

    /// The actions of a window, at a point (`DockWindowMenu.qml`).
    pub fn open_window(
        &mut self,
        window: WindowId,
        minimised: bool,
        (maximised, fullscreen): (bool, bool),
        workspaces: &[(usize, String)],
        at: (f64, f64),
        now: Instant,
    ) {
        let ask = Self::ask(&self.queue);
        let row = |label: &str, act: Act| {
            let ask = ask.clone();
            desk_menu_item(label, move |()| ask(MenuAction::Window(act)))
        };
        let mut items = Vec::new();
        if minimised {
            items.push(row("Restore", Act::Minimise(window, false)));
        } else {
            items.push(row("Minimise", Act::Minimise(window, true)));
            items.push(if maximised {
                row("Unmaximise", Act::Maximise(window, false))
            } else {
                row("Maximise", Act::Maximise(window, true))
            });
            items.push(if fullscreen {
                row("Exit fullscreen", Act::Fullscreen(window, false))
            } else {
                row("Fullscreen", Act::Fullscreen(window, true))
            });
        }
        if !workspaces.is_empty() {
            items.push(desk_menu_separator());
            for (place, name) in workspaces {
                items.push(row(
                    &format!("Move to {name}"),
                    Act::MoveToWorkspace(window, *place),
                ));
            }
        }
        items.push(desk_menu_separator());
        items.push(row("Close", Act::Close(window)));
        self.point_menu(items, at, now);
    }

    fn point_menu(&mut self, items: Vec<DeskMenuItem>, at: (f64, f64), now: Instant) {
        let point = self.local(at.0, at.1);
        let list = desk_menu(items)
            .compact()
            .open_ms(80)
            .output(self.output.width as f32, self.output.height as f32)
            .name("Dock menu");
        self.start(DeskMenuAt::Point(point), list, false, now);
    }

    /// Presses and releases Escape on a menu's root: its card fades out.
    fn escape(open: &mut Open) {
        for pressed in [true, false] {
            open.root.input(&Input::Key {
                key: "Escape".to_owned(),
                text: String::new(),
                pressed,
                repeat: false,
                modifiers: Modifiers::default(),
            });
        }
    }

    /// Whether a menu is open and has not begun to close: the keys go to it.
    pub fn takes_keys(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.closed.is_none())
    }

    /// A key the host sent to the dock's node while a menu is open. The menu's popup holds the seat's keyboard and names the
    /// opener as the one to hear its keys, and the opener of a dock menu is this root, not the dock's own.
    pub fn key(&mut self, input: &Input) {
        if let Some(open) = &mut self.open {
            open.root.input(input);
        }
    }

    /// Closes the menu the way Escape does: it fades out.
    pub fn close(&mut self) {
        if let Some(open) = &mut self.open {
            Self::escape(open);
        }
    }

    /// The output changed size or place: the menus that open next are sized and placed for it.
    pub fn set_output(&mut self, output: Place) {
        self.output = output;
    }

    /// Puts the menu that is open away for another: its card fades out and its root stays until the card is gone.
    fn retire(&mut self, now: Instant) {
        if let Some(mut open) = self.open.take() {
            Self::escape(&mut open);
            // The root hears Escape when it runs: run it now, so its card starts to close at once and not at the next turn that
            // happens to come (the root is let go only once its card has gone: the card reads the root's state).
            open.root.tick(now);
            let _ = open.root.render(&mut open.frame);
            self.retired.push((open, now));
        }
    }

    fn close_now(&mut self) {
        if let Some(open) = self.open.take() {
            self.popups.unbind(open.root.id());
        }
    }

    /// Runs the root, and drops it once its menu has closed and had time to fade. `Some(app)` when a menu has just gone, `app`
    /// saying whether it was an app menu.
    pub fn tick(&mut self, now: Instant) -> Option<bool> {
        let mut gone = None;
        for (open, _) in &mut self.retired {
            open.root.tick(now);
            let _ = open.root.render(&mut open.frame);
        }
        let (done, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retired)
            .into_iter()
            .partition(|(open, since)| {
                now.duration_since(*since) >= LINGER
                    && self.popups.open_count_of(open.root.id()) == 0
            });
        self.retired = kept;
        for (open, _) in done {
            self.popups.unbind(open.root.id());
            if open.app {
                gone = Some(true);
            }
        }
        let Some(open) = self.open.as_mut() else {
            return gone;
        };
        open.root.tick(now);
        let _ = open.root.render(&mut open.frame);
        let popups = self.popups.open_count_of(open.root.id());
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
        if done {
            let app = open.app;
            self.close_now();
            // An app menu that was put away for this menu and finished in the same turn has gone too: the model has to hear it,
            // or it keeps the tile's menu as open and the next right click on the tile closes a menu that is not there.
            return Some(app || gone == Some(true));
        }
        gone
    }

    /// When a root next has to run without anything arriving: its own animation, or the end of the time its menu is given to
    /// fade or to appear. A menu that opens, and a popup that goes, wake the plugin themselves (the root's waker, and
    /// [`EmbedPopups::set_waker`]).
    pub fn next_frame_due(&self) -> Option<Instant> {
        let own = |open: &Open| open.root.next_frame_due();
        let open = self.open.iter().flat_map(|open| {
            let ends = match open.closed {
                Some(at) => Some(at + LINGER),
                None if !open.seen => Some(open.since + GIVE_UP),
                None => None,
            };
            [own(open), ends]
        });
        // A retired root waits for its card too: while the card is up past the time, its going wakes the plugin.
        let now = Instant::now();
        let retired = self.retired.iter().flat_map(|(open, since)| {
            let ends = *since + LINGER;
            let ends =
                (ends > now || self.popups.open_count_of(open.root.id()) == 0).then_some(ends);
            [own(open), ends]
        });
        open.chain(retired).flatten().min()
    }
}

/// A player's card in a menu: it reads what the menu last knew of the player, so its time and buttons follow the player while the
/// menu stays open.
#[derive(Clone)]
struct LiveMedia {
    views: State<Vec<MediaView>>,
    index: usize,
    /// The icon of the application the menu is of: the card is in its colour.
    icon: String,
    on_action: EventHandler<MediaAction>,
}

impl PartialEq for LiveMedia {
    fn eq(&self, other: &Self) -> bool {
        self.views == other.views
            && self.index == other.index
            && self.icon == other.icon
            && self.on_action == other.on_action
    }
}

impl Component for LiveMedia {
    fn render(&self) -> impl IntoElement {
        let view = self
            .views
            .read()
            .get(self.index)
            .cloned()
            .unwrap_or_default();
        media_card(view, self.on_action.clone()).icon(self.icon.clone())
    }
}

/// The rows of the app menu (`DockAppMenu.qml:98-267`).
fn app_rows(menu: &AppMenu, ask: &(impl Fn(MenuAction) + Clone + 'static)) -> Vec<DeskMenuItem> {
    let mut items = Vec::new();
    let group = menu.group.clone();
    items.push({
        let (ask, group) = (ask.clone(), group.clone());
        desk_menu_item(
            if menu.pinned {
                "Unpin from dock"
            } else {
                "Pin to dock"
            },
            move |()| ask(MenuAction::Pin(group.clone())),
        )
        .enabled(menu.can_pin)
    });
    if menu.has_entry {
        let (ask, group) = (ask.clone(), group.clone());
        items.push(desk_menu_item("Launch new...", move |()| {
            ask(MenuAction::LaunchNew(group.clone()));
        }));
    }
    if !menu.actions.is_empty() {
        items.push(desk_menu_separator());
        items.push(desk_menu_section(menu.name.clone()));
        for (id, name) in &menu.actions {
            let (ask, group, id) = (ask.clone(), group.clone(), id.clone());
            items.push(desk_menu_item(name.clone(), move |()| {
                ask(MenuAction::DesktopAction(group.clone(), id.clone()));
            }));
        }
    }
    if !menu.windows.is_empty() || menu.loading {
        items.push(desk_menu_separator());
        items.push(desk_menu_section("Open windows"));
        for row in &menu.windows {
            let (activate, more, close) = (ask.clone(), ask.clone(), ask.clone());
            let id = row.id;
            items.push(
                desk_menu_item(row.label.clone(), move |()| {
                    activate(MenuAction::ActivateWindow(id));
                })
                .icon(menu.icon.clone())
                .selected(row.selected)
                .button(desk_row_button(
                    RowGlyph::More,
                    "Window actions",
                    move |()| {
                        more(MenuAction::WindowActions(id, (0.0, 0.0)));
                    },
                ))
                .button(desk_row_button(
                    RowGlyph::Close,
                    "Close window",
                    move |()| {
                        close(MenuAction::CloseWindow(id));
                    },
                )),
            );
        }
        if menu.loading {
            let (cancel, group) = (ask.clone(), group.clone());
            items.push(
                desk_menu_item("Loading...", |()| {})
                    .loading(true)
                    .icon(menu.icon.clone())
                    .button(desk_row_button(RowGlyph::Close, "Cancel", move |()| {
                        cancel(MenuAction::CancelLaunch(group.clone()));
                    })),
            );
        }
    }
    items
}

/// Carries out what the model asked of a popup.
pub fn carry_out(plugin: &Rc<Plugin>, effect: Effect) {
    plugin.popup_effect(effect);
}
/// Where each window row of the app menu starts, down from the top of its rows: a row is 38 px, a separator 8, a section's
/// heading 21, with 2 px between them.
fn window_row_tops(menu: &AppMenu) -> Vec<(WindowId, f32)> {
    const ROW: f32 = 38.0;
    const SEPARATOR: f32 = 8.0;
    const SECTION: f32 = 21.0;
    const GAP: f32 = 2.0;
    let mut top = 0.0;
    if !menu.players.is_empty() {
        top += menu.players.len() as f32 * (MEDIA_HEIGHT + GAP) + SEPARATOR + GAP;
    }
    if !menu.cards.is_empty() {
        let cards: Vec<CardData> = menu.cards.iter().map(card_data).collect();
        top += notification_list_height(&cards, WIDE - 16.0, NOTIFICATION_LIST_MAX) + GAP;
        top += SEPARATOR + GAP;
    }
    top += ROW + GAP;
    if menu.has_entry {
        top += ROW + GAP;
    }
    if !menu.actions.is_empty() {
        top += SEPARATOR + GAP + SECTION + GAP;
        top += menu.actions.len() as f32 * (ROW + GAP);
    }
    top += SEPARATOR + GAP + SECTION + GAP;
    menu.windows
        .iter()
        .enumerate()
        .map(|(index, row)| (row.id, top + index as f32 * (ROW + GAP)))
        .collect()
}

/// What a notification's card of the menu shows.
fn card_data(card: &Card) -> CardData {
    CardData {
        app_name: card.app_name.clone(),
        icon: card.icon.clone(),
        summary: card.summary.clone(),
        body: card.body.clone(),
        time: card.time.clone(),
        time_spoken: card.time_spoken.clone(),
        image: card.image.clone(),
        large_image: card.large_image,
        actions: card
            .actions
            .iter()
            .map(|(key, label)| CardAction {
                key: key.clone(),
                label: label.clone(),
            })
            .collect(),
        clickable: card.clickable,
    }
}
