//! The plugin: the bar surface on the primary output, the data that feeds it and the answers to what it asks.
//!
//! The bar is drawn on one output only, the one the QML bar picks (`design/shell.md`, "Decisions"). Its popups are other
//! plugins' business (Control Centre, notification history, search) or this one's (calendar, menus), and a bar control asks for
//! them through plugin events ([`crate::events`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bingux_shell_host::Say;
use bingux_shell_host::embed::{EmbedContent, EmbedPopups, menu_look, menu_tokens};
use bingux_shell_host::panels;
use bingux_shell_host::{
    Anchor, Attach, Band, Blur, Content, Edge, LateWaker, Look, Outputs, Rect, Size, SurfaceSpec,
};
use bingux_shell_panes::calendar_state::View;
use bingux_shell_panes::desk::{self, Desk};
use bingux_shell_panes::tooltip::{Place, Tooltips};
use bingux_shell_panes::ui::{
    Actions as PaneActions, CalendarCommand, MetricsCommand, ServicesCommand, Tip,
};
use bingux_ui::desktop::{AnchorRect, desktop_scope, flat_desktop_scope};
use bingux_ui::embed::view::*;
use bingux_ui::embed::{Appearance, Shared};
use gnoblin::hooks::{InputKind, Verdict};
use gnoblin::services::Val;
use gnoblin::tree::Value;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::clock;
use crate::config::Config;
use crate::events::{self, Action};
use crate::layout;
use crate::model::{BarMenu, Hub, Keyboard, Model, Panel};
use crate::popups::{self, Card, Notify, Popups};
use crate::ui::bar::{Bar, Join};
use crate::ui::menus::MenuKind;
use crate::ui::{Actions, Ctx, Slot, TrayClick};
use crate::words;

/// The bar's height, `Theme.barHeight`.
pub const BAR_HEIGHT: u32 = 32;

/// The keysyms of the two Super keys, `Super_L` and `Super_R`.
const SUPER: [u32; 2] = [0xffeb, 0xffec];

/// How long the seat has to report the layout it is asked for before the call counts as failed, in milliseconds.
const KEYBOARD_REPORT_MS: u32 = 3000;

/// A layout call to the seat that has not ended: its serial, the layout it asks for and what to do when it ends.
struct Inflight {
    serial: u64,
    index: usize,
    done: Box<dyn FnOnce(bool)>,
}

/// What the bar's controls ask for, answered with plugin events.
pub struct Plugin {
    host: Host,
    me: std::rc::Weak<Plugin>,
    hub: Hub,
    areas: RefCell<HashMap<Slot, AnchorRect>>,
    output: RefCell<String>,
    /// The bar's top left in global logical pixels.
    origin: std::cell::Cell<(f64, f64)>,
    tooltips: Tooltips<Slot>,
    popups: Rc<Popups>,
    /// The monitor's and the calendar's workers and commands, shared with the sidebar.
    desk: Desk,
    ctx: RefCell<Option<Ctx>>,
    bar_width: std::cell::Cell<f32>,
    /// What the bar's tree reads of its place: its width and what a sidebar beside it does to its divider.
    shape: RefCell<Option<Shared<Shape>>>,
    /// The look at `bingux.toml` and `top-bar.ini`, which ends with the plugin.
    layout_watch: RefCell<Option<bingux_config::Watch>>,
    /// The compositor, for switching workspaces.
    gnoblin: RefCell<Option<Gnoblin>>,
    /// The layout the compositor is to be asked for next, by its kind and id (`pendingSource`): one place, so the press that came
    /// last is the one that goes out.
    pending: RefCell<Option<(String, String)>>,
    /// The call to the seat that is out, if one is.
    inflight: RefCell<Option<Inflight>>,
    /// How many layout calls were made: the next one's serial.
    calls: std::cell::Cell<u64>,
    /// Whether the menu stays up when the call that is out returns (`keepOpenAfterSelection`).
    keep_open: std::cell::Cell<bool>,
    /// The Super keys that are down, one bit for each of [`SUPER`], kept by the input filter of `follow_super`.
    held: Arc<AtomicU8>,
    /// Set by that filter on the compositor's thread when a Super key goes up; read on the plugin's thread when the wake comes.
    released: Arc<AtomicBool>,
    wake: LateWaker,
    tray: crate::tray::Handle,
}

impl Plugin {
    /// The sidebar beside the bar changed: the bar's origin moves with its node, and its divider with the corner joins.
    fn inset_changed(&self, connector: &str, insets: bingux_shell_host::Insets) {
        if *self.output.borrow() != connector {
            return;
        }
        if let Some(output) = self.popups.output() {
            self.origin
                .set((output.x + f64::from(insets.left), output.y));
        }
        if let Some(shape) = self.shape.borrow().as_ref() {
            shape.set(Shape {
                join: join_of(insets),
                ..shape.get()
            });
        }
    }

    pub fn new(
        host: Host,
        hub: Hub,
        monitors_file: Option<std::path::PathBuf>,
        wake: &LateWaker,
    ) -> Rc<Self> {
        let tooltips = Tooltips::new(host.clone(), "top-bar");
        let (host_for_notify, hub_model) = (host.clone(), hub.model);
        let desk = Desk::start(hub.panes.clone(), monitors_file, wake);
        Rc::new_cyclic(|me| Self {
            host,
            me: me.clone(),
            hub,
            tooltips,
            desk,
            popups: Popups::new(Rc::new(Notifier {
                host: host_for_notify,
                model: hub_model,
            })),
            ctx: RefCell::default(),
            bar_width: std::cell::Cell::default(),
            shape: RefCell::default(),
            layout_watch: RefCell::default(),
            gnoblin: RefCell::default(),
            pending: RefCell::default(),
            inflight: RefCell::default(),
            calls: std::cell::Cell::default(),
            keep_open: std::cell::Cell::default(),
            held: Arc::default(),
            released: Arc::default(),
            wake: wake.clone(),
            tray: crate::tray::start(wake),
            areas: RefCell::default(),
            output: RefCell::default(),
            origin: std::cell::Cell::default(),
        })
    }

    /// The control `slot` is at, in the surface's coordinates (the bar is at the output's origin).
    pub fn area_of(&self, slot: &Slot) -> Option<AnchorRect> {
        self.areas.borrow().get(slot).copied()
    }

    /// The middle of a control in global logical pixels, for an item that places a window of its own.
    fn screen_point(&self, slot: &Slot) -> (i32, i32) {
        let origin = self.origin.get();
        self.area_of(slot).map_or((0, 0), |area| {
            (
                (origin.0 + f64::from(area.x + area.width / 2.0)).round() as i32,
                (origin.1 + f64::from(area.y + area.height)).round() as i32,
            )
        })
    }

    /// Asks for the menu of a tray item; it opens when the worker has read it.
    fn open_tray_menu(&self, key: &str) {
        self.tray.send(crate::tray::Command::Menu {
            key: key.to_owned(),
        });
    }

    /// Opens the menu the tray worker read, under its item, unless it has nothing to choose from (`hasMenuItems`).
    fn open_tray_menu_of(&self, key: String, menu: bingux_sni::Menu) {
        if !menu
            .root
            .children
            .iter()
            .any(|entry| entry.visible && !entry.separator)
        {
            return;
        }
        let index = self
            .hub
            .model
            .tray
            .peek()
            .iter()
            .position(|item| item.key == key)
            .unwrap_or(0);
        self.show_menu(
            Slot::Tray(key.clone()),
            Panel::Tray(index),
            MenuKind::Tray {
                key,
                menu: Rc::new(menu),
            },
        );
    }

    /// Has the bar open a menu under the control at `slot`; it replaces a card or a menu that is up.
    fn show_menu(&self, slot: Slot, panel: Panel, kind: MenuKind) {
        let Some(anchor) = self.area_of(&slot) else {
            return;
        };
        self.popups.close();
        self.tooltips.clear();
        let mut state = self.hub.model.menus;
        let mut menus = state.peek().clone();
        menus.serial += 1;
        menus.open = Some(BarMenu {
            anchor,
            panel,
            kind,
        });
        state.set(menus);
        self.hub.wake();
    }

    /// Closes the menu that is up, if any.
    pub fn close_menu(&self) {
        let mut state = self.hub.model.menus;
        let mut menus = state.peek().clone();
        if menus.open.take().is_some() {
            menus.serial += 1;
            state.set(menus);
            self.hub.wake();
        }
    }

    /// Whether the keyboard layouts' menu is up.
    fn keyboard_menu_up(&self) -> bool {
        self.hub
            .model
            .menus
            .peek()
            .open
            .as_ref()
            .is_some_and(|menu| menu.panel == Panel::Keyboard)
    }

    /// Asks the seat for the layout `kind` and `id` of the list the bar holds, for a caller that is not the bar's own menu (the
    /// lock screen, through `top-bar::keyboard-select`). The bar's selection state is left alone: the seat answers with a change of
    /// `active_input_source`, which the bar follows like any other. The call is sent, not awaited, because an export answers in the
    /// turn it runs in (`Host::export` takes `FnMut(&[Val]) -> Result<Val>`) and the seat's change event reaches this thread in a
    /// later turn: an export that waited for it would block the thread that delivers it. A caller that needs to know the layout
    /// changed reads `top-bar::keyboard` again within a bound of its own.
    fn select_layout(&self, kind: &str, id: &str) -> Result<(), String> {
        let keyboard = self.hub.model.keyboard.peek().clone();
        let index = keyboard
            .sources
            .iter()
            .position(|source| source.kind == kind && source.id == id)
            .ok_or_else(|| format!("the seat lists no keyboard layout {kind}:{id}"))?;
        let index = i64::try_from(index).map_err(|error| error.to_string())?;
        let seat = self.host.seat().map_err(|error| error.to_string())?;
        seat.select_input_source(index)
            .map_err(|error| error.to_string())
    }

    /// Chooses layout `index` of the seat's list (`selectSource`, `InputSourceSelector.qml:88-95`). The one asked for last waits
    /// in a single place while a call is awaited, so a press that comes then replaces an earlier one that has not gone out, and
    /// goes out when the call returns. `keep_open` is whether the menu stays up when the call has returned.
    fn select_source(&self, index: usize, keep_open: bool) {
        let keyboard = self.hub.model.keyboard.peek().clone();
        let Some(source) = keyboard.sources.get(index) else {
            return;
        };
        *self.pending.borrow_mut() = Some((source.kind.clone(), source.id.clone()));
        self.keep_open.set(keep_open);
        if keyboard.error {
            self.hub.set_keyboard(Keyboard {
                error: false,
                ..keyboard
            });
        }
        self.dispatch_pending();
    }

    /// Sends the layout that waits, unless a call is out or the list no longer has it (`dispatchSelection`,
    /// `InputSourceSelector.qml:97-102`). The selector takes no input while the call is out; when it ends, the layout that
    /// waited goes next, else a menu that was not to stay up closes, and a failure shows "Could not change keyboard layout" in
    /// the menu (`InputSourceSelector.qml:229-239`).
    ///
    /// The seat's `select_input_source` takes effect at once and gives no answer (Gnoblin's `seat.toml`), so the call ends when
    /// the seat reports the layout asked for (`seat_moved`), at once when that layout is already the one in use (the seat has
    /// nothing to report), or when an answer comes, if a Gnoblin gives one. A seat that says nothing for
    /// [`KEYBOARD_REPORT_MS`] failed to change it.
    fn dispatch_pending(&self) {
        let keyboard = self.hub.model.keyboard.peek().clone();
        if keyboard.busy {
            return;
        }
        let Some((kind, id)) = self.pending.borrow_mut().take() else {
            return;
        };
        let Some(index) = keyboard
            .sources
            .iter()
            .position(|source| source.kind == kind && source.id == id)
        else {
            return;
        };
        let in_use = keyboard.current == Some(index);
        self.hub.set_keyboard(Keyboard {
            busy: true,
            error: false,
            ..keyboard
        });
        let me = self.me.clone();
        let done = move |worked: bool| {
            let Some(plugin) = me.upgrade() else {
                return;
            };
            let keyboard = plugin.hub.model.keyboard.peek().clone();
            plugin.hub.set_keyboard(Keyboard {
                busy: false,
                error: !worked,
                ..keyboard
            });
            if !worked {
                plugin.pending.borrow_mut().take();
            } else if plugin.pending.borrow().is_some() {
                plugin.dispatch_pending();
            } else if !plugin.keep_open.get() {
                plugin.close_menu();
            }
        };
        let serial = self.calls.get() + 1;
        self.calls.set(serial);
        *self.inflight.borrow_mut() = Some(Inflight {
            serial,
            index,
            done: Box::new(done),
        });
        if in_use {
            self.settle(serial, true);
            return;
        }
        let answered = self.me.clone();
        let sent = self.host.seat().and_then(|seat| {
            seat.call_with(
                "select_input_source",
                &[Value::from(index as i64)],
                move |answer| {
                    if let Some(plugin) = answered.upgrade() {
                        plugin.settle(serial, answer.error.is_none());
                    }
                },
            )
        });
        match sent {
            Ok(_) => {
                let me = self.me.clone();
                let _ = self.host.after(KEYBOARD_REPORT_MS, move |_| {
                    if let Some(plugin) = me.upgrade() {
                        plugin.settle(serial, false);
                    }
                });
            }
            Err(error) => {
                self.host.say(
                    LogLevel::Warn,
                    &format!("top-bar: keyboard layout {index} could not be asked for: {error}"),
                );
                self.settle(serial, false);
            }
        }
    }

    /// Ends the layout call `serial` once, as it worked or not. The answer, the seat's report and the wait that ran out can all
    /// come for one call, and only the first counts. A call that ended and has a successor is left alone.
    fn settle(&self, serial: u64, worked: bool) {
        let ended = {
            let mut inflight = self.inflight.borrow_mut();
            if inflight.as_ref().is_some_and(|call| call.serial == serial) {
                inflight.take()
            } else {
                None
            }
        };
        if let Some(call) = ended {
            (call.done)(worked);
        }
    }

    /// The seat's active layout moved: a call that asked for it has worked.
    fn seat_moved(&self) {
        let asked = self
            .inflight
            .borrow()
            .as_ref()
            .map(|call| (call.serial, call.index));
        let Some((serial, index)) = asked else {
            return;
        };
        let active = self.host.seat().and_then(|seat| seat.active_input_source());
        if active.is_ok_and(|active| active == index as i64) {
            self.settle(serial, true);
        }
    }

    /// Super+Space (with Shift, backwards): the layout after the one the menu is lit at, or after the one in use when no menu is
    /// up, and the menu shown at it until Super is let go (`cycleSource` and `finishCycle`, `InputSourceSelector.qml:105-119,
    /// 121-143`). The layout is chosen as the key goes down, as the QML does; letting Super go closes the menu. The menu takes
    /// no keyboard meanwhile, so the window being typed in keeps it. With no layout to move to nothing happens, and the chord is
    /// still taken as the QML's shortcut session took it; the answer is whether the chord is taken.
    pub fn cycle_keyboard(&self, backward: bool) -> bool {
        let keyboard = self.hub.model.keyboard.peek().clone();
        let up = self.keyboard_menu_up();
        let from = if up {
            keyboard.selected.or(keyboard.current)
        } else {
            keyboard.current
        };
        let Some(index) = crate::xkb::cycled(from, keyboard.sources.len(), backward) else {
            return true;
        };
        let next = Keyboard {
            selected: Some(index),
            cycling: true,
            ..keyboard
        };
        self.hub.set_keyboard(next.clone());
        if !up {
            self.show_menu(Slot::Keyboard, Panel::Keyboard, MenuKind::Keyboard(next));
        }
        self.select_source(index, true);
        // Super was let go before this turn (a quick tap): the filter saw the release first, so the menu closes now.
        if self.held.load(Ordering::SeqCst) == 0 {
            self.finish_cycle();
        }
        true
    }

    /// Starts the input filter that follows the Super keys for the life of the plugin. A binding hears a press and no release, and
    /// a filter installed when the binding fires could come after a quick tap's release, so this one is always there: it keeps
    /// which Super keys are down in `held`, and on a release sets `released` and wakes the plugin thread. It does nothing else and
    /// passes every event on, and its cost is a keysym compare on each key event.
    fn follow_super(&self) {
        let (held, flag, wake) = (
            Arc::clone(&self.held),
            Arc::clone(&self.released),
            self.wake.clone(),
        );
        let installed = self.host.input_filter(0, move |event, _| {
            if event.kind == InputKind::Key
                && let Some(bit) = SUPER.iter().position(|keysym| *keysym == event.keysym)
            {
                if event.pressed() {
                    held.fetch_or(1 << bit, Ordering::SeqCst);
                } else {
                    held.fetch_and(!(1 << bit), Ordering::SeqCst);
                    flag.store(true, Ordering::SeqCst);
                    wake.wake();
                }
            }
            Verdict::Pass
        });
        // Dropping the subscription leaves the filter in place for the plugin's life (`scoped` is the guard that unsubscribes).
        if let Err(error) = installed {
            self.host.say(
                LogLevel::Warn,
                &format!("top-bar: Super let go cannot be heard, so the layouts' menu does not wait for it: {error}"),
            );
        }
    }

    /// Runs in the turn the filter's wake asks for: closes the menu when Super was let go.
    pub fn drain_release(&self) {
        if self.released.swap(false, Ordering::SeqCst) {
            self.finish_cycle();
        }
    }

    /// Closes a menu that Super+Space opened (`finishCycle`).
    fn finish_cycle(&self) {
        let keyboard = self.hub.model.keyboard.peek().clone();
        if keyboard.cycling {
            self.close_menu();
            self.hub.set_keyboard(Keyboard {
                cycling: false,
                selected: None,
                ..keyboard
            });
        }
    }

    /// Says the tooltip's words again if they changed while the pointer rests: the QML tooltip's text is a binding, so the bubble
    /// shows what the control would say now.
    pub fn refresh_tip(&self) {
        match self.tooltips.watching() {
            // A row's words come with its hover; the tooltip goes with the popup that held the row.
            Some(slot @ Slot::Row(_)) => {
                if !self.popups.is_open(Panel::Metrics) {
                    self.tooltips.release(slot);
                }
            }
            Some(slot) => Actions::hover(self, slot, true),
            None => {}
        }
    }

    /// Takes what the tray worker found.
    pub fn drain_tray(&self) {
        use crate::tray::Message;
        for message in self.tray.drain() {
            match message {
                Message::Items(items) => {
                    let mut tray = self.hub.model.tray;
                    tray.set(items.iter().map(crate::tray::bar_item).collect());
                    self.hub.wake();
                }
                Message::Menu { key, menu } => self.open_tray_menu_of(key, menu),
                Message::Trouble(text) => {
                    self.host.say(LogLevel::Warn, &format!("top-bar: {text}"))
                }
                Message::MenuFailed { key } => {
                    self.host.say(
                        LogLevel::Warn,
                        &format!("top-bar: the menu of {key} could not be read"),
                    );
                }
            }
        }
    }

    /// Asks for the service list again when the Services page is the one showing.
    pub fn refresh_services(&self) {
        self.desk
            .refresh_services(self.popups.is_open(Panel::Metrics));
    }

    /// Whether the bar's panel `name` is up: a card of its own, or the keyboard's menu.
    fn panel_open(&self, name: &str) -> bool {
        match name {
            "calendar" => self.popups.is_open(Panel::Calendar),
            "metrics" => self.popups.is_open(Panel::Metrics),
            _ => self
                .hub
                .model
                .menus
                .peek()
                .open
                .as_ref()
                .is_some_and(|menu| menu.panel == Panel::Keyboard),
        }
    }

    /// `top-bar::panel NAME ACTION`: opens, closes or toggles a panel of the bar as a press on its control does, and answers whether
    /// it is up now.
    ///
    /// # Errors
    ///
    /// The panel is not one the bar owns, the action is unknown, or the panel did not come up (its control is not on the bar, or
    /// the keyboard has no sources to choose from).
    pub fn panel_call(&self, name: &str, action: &str) -> Result<bool, String> {
        if !events::OWN_PANELS.contains(&name) {
            return Err(format!("Unknown panel: {name}"));
        }
        let open = self.panel_open(name);
        let Some(want) = events::wanted(action, open)? else {
            return Ok(open);
        };
        if want != open {
            if want {
                match name {
                    "calendar" => Actions::press(self, Slot::Clock),
                    "metrics" => Actions::metrics_page(self, false),
                    _ => Actions::press(self, Slot::Keyboard),
                }
            } else {
                self.popups.close();
                self.close_menu();
            }
        }
        let now = self.panel_open(name);
        if now == want {
            Ok(now)
        } else {
            Err(format!("The {name} panel could not be opened here"))
        }
    }

    /// The two second tick that moves the chart's end.
    pub fn tick_desk(&self) {
        self.desk.tick(now_ms());
    }

    /// Takes what the workers made; a confirmation of a service action goes by itself, so one more look is asked for when it
    /// is due.
    pub fn drain_desk(&self) {
        let drained = self.desk.drain(now_ms());
        if drained.confirmed {
            let me = self.me.clone();
            let _ = self
                .host
                .after(desk::STATUS_SHOWN.as_millis() as u32 + 20, move |_| {
                    if let Some(plugin) = me.upgrade() {
                        plugin.drain_desk();
                    }
                });
        }
    }

    /// Opens or closes a panel this plugin owns; `false` when the panel is another plugin's.
    fn own_panel(&self, panel: &str, slot: &Slot, anchor: AnchorRect) -> bool {
        let Some(ctx) = self.ctx.borrow().clone() else {
            return false;
        };
        let origin = self.origin.get();
        let global = Rect::new(
            origin.0 + f64::from(anchor.x),
            origin.1 + f64::from(anchor.y),
            f64::from(anchor.width),
            f64::from(anchor.height),
        );
        let _ = slot;
        let width = self.bar_width.get();
        let card = match panel {
            "overflow" => {
                let items = crate::ui::bar::overflowed(&ctx.model(), ctx.config(), width);
                if items.is_empty() {
                    return true;
                }
                // The widest item and 8 px of padding each side; each control is 32 px tall, 8 px apart.
                let widest = items.iter().map(|(_, w)| f64::from(*w)).fold(0.0, f64::max);
                let height = items.len() as f64 * 32.0 + (items.len() - 1) as f64 * 8.0 + 16.0;
                Card {
                    panel: Panel::Overflow,
                    name: "overflow",
                    anchor: global,
                    size: ((widest + 16.0).max(200.0), height),
                    align: layout::Align::Right,
                    root: Box::new(move || {
                        popups::card(crate::ui::bar::OverflowList {
                            ctx: ctx.clone(),
                            width,
                        })
                    }),
                    keyboard: true,
                    on_escape: None,
                }
            }
            "metrics" => {
                let view = *ctx.model().metrics_view.peek();
                let room = layout::max_popup_height(
                    place_output(&self.popups).unwrap_or(Rect::new(0.0, 0.0, 1920.0, 1080.0)),
                    global,
                );
                let size = bingux_shell_panes::ui::metrics::size(view, room);
                Card {
                    panel: Panel::Metrics,
                    name: "metrics",
                    anchor: global,
                    size,
                    align: layout::Align::Right,
                    root: Box::new(move || {
                        popups::card(bingux_shell_panes::ui::calendar::padded(
                            bingux_shell_panes::ui::metrics::MetricsPopup {
                                ctx: ctx.panes().clone(),
                            },
                        ))
                    }),
                    keyboard: true,
                    on_escape: None,
                }
            }
            "keyboard" => {
                let keyboard = self.hub.model.keyboard.peek().clone();
                if !keyboard.available || keyboard.sources.is_empty() || keyboard.busy {
                    return true;
                }
                // `openMenu`: the layout in use is lit, and the menu takes the keyboard as any other.
                let keyboard = Keyboard {
                    error: false,
                    selected: None,
                    cycling: false,
                    ..keyboard
                };
                self.hub.set_keyboard(keyboard.clone());
                self.show_menu(
                    Slot::Keyboard,
                    Panel::Keyboard,
                    MenuKind::Keyboard(keyboard),
                );
                return true;
            }
            "workspaces" => {
                let count = self.hub.model.workspaces.peek().len();
                if count == 0 {
                    // `onVisibleChanged: if (visible && !WorkspaceState.available) visible = false`.
                    return true;
                }
                let list_ctx = ctx.clone();
                Card {
                    panel: Panel::Workspaces,
                    name: "workspaces",
                    anchor: global,
                    size: crate::ui::menus::workspace_list_size(count),
                    align: layout::Align::Right,
                    root: Box::new(move || {
                        popups::card(bingux_shell_panes::ui::calendar::padded(
                            crate::ui::menus::workspace_list(&list_ctx),
                        ))
                    }),
                    keyboard: true,
                    on_escape: None,
                }
            }
            "calendar" => {
                let now = now_ms();
                let mut view = View::opened(now, self.hub.model.calendar.peek().source);
                self.desk.ask_range(&mut view);
                let size = bingux_shell_panes::ui::calendar::size(&view);
                let mut state = self.hub.model.calendar;
                state.set(view);
                let escape_ctx = ctx.clone();
                Card {
                    panel: Panel::Calendar,
                    name: "calendar",
                    anchor: global,
                    size,
                    align: layout::Align::Centre,
                    root: Box::new(move || {
                        popups::card(bingux_shell_panes::ui::calendar::padded(
                            bingux_shell_panes::ui::calendar::Calendar {
                                ctx: ctx.panes().clone(),
                            },
                        ))
                    }),
                    keyboard: true,
                    on_escape: Some(Rc::new(move || {
                        let level = escape_ctx.model().calendar.peek().level;
                        if level > 0 {
                            escape_ctx.panes().actions().calendar(CalendarCommand::Back);
                            true
                        } else {
                            false
                        }
                    })),
                }
            }
            _ => return false,
        };
        self.tooltips.clear();
        self.close_menu();
        self.popups.toggle(card);
        true
    }

    fn request(&self, panel: &str, slot: &Slot) {
        let Some(anchor) = self.area_of(slot) else {
            return;
        };
        if self.own_panel(panel, slot, anchor) {
            return;
        }
        let output = self.output.borrow().clone();
        if let Err(error) = self.host.emit_event(
            panels::REQUEST,
            &events::request(panel, Action::Toggle, anchor, &output),
        ) {
            self.host.say(
                LogLevel::Warn,
                &format!("top-bar: the {panel} panel could not be asked for: {error}"),
            );
        }
    }
}

impl Actions for Plugin {
    fn toggle_search(&self) {
        self.request("search", &Slot::Search);
    }

    fn press(&self, slot: Slot) {
        self.tooltips.clear();
        match slot {
            Slot::Controls => self.request("controls", &Slot::Controls),
            Slot::Bell => self.request("notifications", &Slot::Bell),
            Slot::Clock => self.request("calendar", &Slot::Clock),
            Slot::Keyboard => self.request("keyboard", &Slot::Keyboard),
            Slot::More => self.request("overflow", &Slot::More),
            Slot::Workspaces => self.request("workspaces", &Slot::Workspaces),
            _ => {}
        }
    }

    fn metrics_page(&self, customise: bool) {
        self.tooltips.clear();
        let mut state = self.hub.model.metrics_view;
        let mut view = *state.peek();
        // The same control closes it; the other page replaces it (`showPage`).
        let open = self.popups.is_open(Panel::Metrics);
        if open && view.customising != customise {
            self.popups.close();
        }
        view.customising = customise;
        view.page = bingux_shell_panes::ui::metrics::Page::Usage;
        state.set(view);
        self.request("metrics", &Slot::Metrics);
    }

    fn area(&self, slot: Slot, area: AnchorRect) {
        self.areas.borrow_mut().insert(slot, area);
    }

    fn hover(&self, slot: Slot, entered: bool) {
        if slot == Slot::Capture {
            // The hover time is what a stop trims the recording to, and the tooltip below says so.
            crate::recording::hover(&self.hub, entered);
        }
        if !entered {
            self.tooltips.release(slot);
            return;
        }
        let model = &self.hub.model;
        let tips = self
            .ctx
            .borrow()
            .as_ref()
            .is_none_or(|ctx| ctx.config().context.tooltips());
        if !tips {
            return;
        }
        if words::suppressed(&slot, model) {
            return;
        }
        if let (Some(anchor), Some(tip)) = (self.area_of(&slot), words::tip_for(&slot, model)) {
            self.tooltips.request(slot, anchor, tip);
        }
    }

    fn tray_click(&self, key: &str, click: TrayClick) {
        use crate::tray::Command;
        let slot = Slot::Tray(key.to_owned());
        let (x, y) = self.screen_point(&slot);
        let item = self
            .hub
            .model
            .tray
            .peek()
            .iter()
            .find(|item| item.key == key)
            .cloned();
        let Some(item) = item else {
            return;
        };
        let key = key.to_owned();
        match click {
            TrayClick::Primary if item.only_menu && item.has_menu => self.open_tray_menu(&key),
            TrayClick::Primary => self.tray.send(Command::Activate { key, x, y }),
            TrayClick::Middle => self.tray.send(Command::Secondary { key, x, y }),
            TrayClick::Secondary if item.has_menu => self.open_tray_menu(&key),
            TrayClick::Secondary => {}
        }
    }

    fn tray_menu_event(&self, key: &str, id: i32, event: bingux_sni::MenuEvent) {
        self.tray.send(crate::tray::Command::Event {
            key: key.to_owned(),
            id,
            event,
        });
    }

    fn select_keyboard(&self, index: usize) {
        self.select_source(index, false);
    }

    fn select_workspace(&self, id: &str) {
        let Some(g) = self.gnoblin.borrow().clone() else {
            return;
        };
        use gnoblin::stdlib::prelude::*;
        if let Err(error) = g
            .workspaces()
            .and_then(|workspaces| workspaces.show_by_id(id))
        {
            self.host.say(
                LogLevel::Warn,
                &format!("top-bar: workspace {id} could not be shown: {error}"),
            );
        }
    }

    fn tray_scroll(&self, key: &str, delta: f64) {
        self.tray.send(crate::tray::Command::Scroll {
            key: key.to_owned(),
            delta: delta.round() as i32,
        });
    }

    fn volume(&self, _delta: f64) {}

    fn stop_sharing(&self) {}

    fn stop_capture(&self, hovered_since_ms: Option<i64>) {
        crate::recording::stop(&self.host, hovered_since_ms);
    }
}

impl PaneActions for Plugin {
    fn row_tip(&self, row: Option<(String, AnchorRect, Tip)>) {
        let Some((key, anchor, tip)) = row else {
            if let Some(slot @ Slot::Row(_)) = self.tooltips.watching() {
                self.tooltips.release(slot);
            }
            return;
        };
        // The row is in the card's coordinates; the tooltip card is placed in the output's.
        let (Some(card), Some(output)) = (self.popups.origin(), self.popups.output()) else {
            return;
        };
        let anchor = AnchorRect {
            x: anchor.x + (card.0 - output.x) as f32,
            y: anchor.y + (card.1 - output.y) as f32,
            ..anchor
        };
        self.tooltips.request(Slot::Row(key), anchor, tip);
    }

    fn metrics(&self, command: MetricsCommand) {
        let host = self.host.clone();
        let chosen = self.desk.metrics_command(command, move |problem| {
            host.say(LogLevel::Warn, &format!("top-bar: {problem}"));
        });
        if let Some(view) = chosen {
            self.popups.resize(Panel::Metrics, |room| {
                bingux_shell_panes::ui::metrics::size(view, room)
            });
        }
    }

    fn services(&self, command: ServicesCommand) {
        self.desk.services_command(command);
    }

    fn calendar(&self, command: CalendarCommand) {
        if let Some(launch) = self.desk.calendar_command(command) {
            self.popups.close();
            desk::launch_calendar(&self.host, "top-bar", launch);
        }
    }
}

/// Tells the other plugins when a card of the bar opens or closes, and the bar which control is selected.
struct Notifier {
    host: Host,
    model: Model,
}

fn panel_name(panel: Panel) -> &'static str {
    match panel {
        Panel::Calendar => "calendar",
        Panel::Metrics => "metrics",
        Panel::Keyboard => "keyboard",
        Panel::Overflow => "overflow",
        Panel::Notifications => "notifications",
        Panel::Controls => "controls",
        Panel::Tray(_) => "tray",
        Panel::Workspaces => "workspaces",
    }
}

impl Notify for Notifier {
    fn opened(&self, panel: Panel) {
        let mut open = self.model.open;
        open.set(vec![panel]);
        panels::opened(&self.host, panel_name(panel));
    }

    fn closed(&self, panel: Panel) {
        let mut open = self.model.open;
        open.set(Vec::new());
        panels::closed(&self.host, panel_name(panel));
    }
}

fn place_output(popups: &Popups) -> Option<Rect> {
    popups.output()
}

/// Whether the bar owns the panel `name`.
fn is_own(name: &str) -> bool {
    matches!(
        name,
        "calendar" | "metrics" | "keyboard" | "overflow" | "tray" | "workspaces"
    )
}

/// The time now, in milliseconds since the epoch.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

/// Reads the clock into the model and arms the timer for its next change (`clockTimer`).
fn tick_clock(host: &Host, hub: &Hub, seconds: bool) {
    let now = now_ms();
    let mut state = hub.model.clock;
    state.set(clock::read(now, seconds));
    hub.wake();
    let next = clock::next_tick_ms(now, seconds);
    let (host_again, hub_again) = (host.clone(), hub.clone());
    if let Err(error) = host.after(next, move |_| tick_clock(&host_again, &hub_again, seconds)) {
        host.say(
            LogLevel::Warn,
            &format!("top-bar: the clock timer could not be armed: {error}"),
        );
    }
}

/// What stands in each zone, from `desktop.layout` and `desktop.widget_options` of `bingux.toml` and the `order` of `top-bar.ini`
/// (`StatusBar.qml:58-61`, `shell.qml:795-875`).
///
/// # Errors
///
/// `bingux.toml` cannot be read or is not valid.
pub fn read_arrangement() -> Result<crate::layout::Arrangement, String> {
    let loaded = bingux_config::load().map_err(|error| error.to_string())?;
    let desktop = loaded.config.desktop;
    let options = desktop
        .widget_options
        .into_iter()
        .map(|(id, options)| {
            (
                id,
                layout::Options {
                    label: options.label,
                    icon: options.icon,
                    width: options.width,
                    display: options.display,
                },
            )
        })
        .collect();
    let containers = desktop
        .containers
        .into_iter()
        .map(|(zone, container)| (zone, container.display))
        .collect();
    Ok(layout::arrange(
        desktop.layout.as_ref(),
        &options,
        &containers,
        &bingux_config::saved_bar_order(),
    ))
}

/// Binds the chords that move to the next and the previous keyboard layout on the main seat.
fn bind_cycle(g: &Gnoblin, plugin: &Rc<Plugin>) {
    use gnoblin::stdlib::prelude::*;
    let host = g.host();
    plugin.follow_super();
    let seat = match g.input().and_then(|input| input.primary()) {
        Ok(seat) => seat,
        Err(error) => {
            host.say(
                LogLevel::Warn,
                &format!("top-bar: the keyboard layouts have no shortcut: {error}"),
            );
            return;
        }
    };
    for (chord, backward) in [("Super+space", false), ("Super+Shift+space", true)] {
        let plugin = Rc::clone(plugin);
        let bound = seat.bind_with(
            chord,
            Some(move |_: &Gnoblin, _event| Ok(plugin.cycle_keyboard(backward))),
            None,
        );
        if let Err(error) = bound {
            host.say(
                LogLevel::Warn,
                &format!("top-bar: {chord} could not be bound: {error}"),
            );
        }
    }
}

/// Tells the plugin when the main seat's active layout moves, which is how a layout call it made is known to have worked.
fn follow_seat_layout(g: &Gnoblin, plugin: &Rc<Plugin>) {
    let me = Rc::downgrade(plugin);
    let followed =
        g.host()
            .on_class_property_changed("seat", "active_input_source", move |_, _, _| {
                if let Some(plugin) = me.upgrade() {
                    plugin.seat_moved();
                }
            });
    if let Err(error) = followed {
        g.host().say(
            LogLevel::Warn,
            &format!("top-bar: the layout in use cannot be followed: {error}"),
        );
    }
}

/// Runs the plugin until the compositor stops it.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let began = std::time::Instant::now();
    let host = g.host().clone();
    let env = |name: &str| std::env::var(name).ok();
    let (mut config, problems) = Config::from_block(&g.config()?, &env);
    let monitors_file = env("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| bingux_statusd_client::preferences::location(&home));
    if let Some(path) = &monitors_file {
        config.monitors = bingux_statusd_client::preferences::load(path);
    }
    config.arrangement = read_arrangement().unwrap_or_else(|error| {
        host.say(
            LogLevel::Warn,
            &format!("top-bar: the bar's layout could not be read from bingux.toml: {error}"),
        );
        layout::arrange(
            None,
            &Default::default(),
            &Default::default(),
            &bingux_config::saved_bar_order(),
        )
    });
    for problem in problems {
        host.say(LogLevel::Warn, &format!("top-bar: {problem}"));
    }
    let model = Model::new(&config);
    let wake = LateWaker::new();
    // A change of `bingux.toml` or `top-bar.ini` while the bar runs (`BinguxPreferences.qml:259-266`): a thread looks at the files,
    // reads them when they changed and queues what it made; the plugin thread applies it in the turn the wake asks for.
    let (arrangements, changed) =
        bingux_shell_panes::wire::channel::<Result<crate::layout::Arrangement, String>>(&wake);
    let layout_watch = bingux_config::watch(
        vec![
            bingux_config::config_path(),
            bingux_config::bar_order_path(),
        ],
        std::time::Duration::from_millis(500),
        move || {
            let _ = arrangements.send(read_arrangement());
        },
    );
    if let Err(error) = &layout_watch {
        host.say(
            LogLevel::Warn,
            &format!("top-bar: changes of bingux.toml are not followed: {error}"),
        );
    }
    let layout_watch = layout_watch.ok();
    let hub = Hub::new(model, wake.clone());
    let plugin = Plugin::new(host.clone(), hub.clone(), monitors_file, &wake);
    *plugin.layout_watch.borrow_mut() = layout_watch;
    *plugin.gnoblin.borrow_mut() = Some(g.clone());
    let ctx = Ctx::new(model, plugin.clone() as Rc<dyn Actions>, config.clone());
    *plugin.ctx.borrow_mut() = Some(ctx.clone());
    tick_clock(&host, &hub, config.clock_seconds);
    // Super+Space and Super+Shift+Space cycle the keyboard layouts (`InputSourceSelector.qml:121-143`).
    bind_cycle(g, &plugin);
    follow_seat_layout(g, &plugin);
    // The recording indicator follows the capture plugin's phases.
    if let Err(error) = crate::recording::start(&host, &hub) {
        host.say(
            LogLevel::Warn,
            &format!("top-bar: the recording indicator cannot follow the capture: {error}"),
        );
    }
    // The sources keep their own bindings alive; the plugin lives as long as the generation.
    match crate::sources::start(g, &hub) {
        Ok(sources) => std::mem::forget(sources),
        Err(error) => host.say(
            LogLevel::Warn,
            &format!("top-bar: the services could not be read: {error}"),
        ),
    }
    let take = {
        let feed =
            crate::system::start(crate::system::Controls::from_names(&config.controls), &wake);
        let hub = hub.clone();
        let plugin = plugin.clone();
        let host = host.clone();
        let said = RefCell::new(None::<String>);
        // What the workers made is read when they wake the loop, never on a timer.
        move || {
            plugin.drain_tray();
            plugin.drain_desk();
            plugin.drain_release();
            // The newest layout the watch read; the bar redraws from the state. A file that cannot be read (half written, or not
            // valid) leaves the bar as it is and is said once.
            match changed.try_iter().last() {
                Some(Ok(arrangement)) => {
                    said.borrow_mut().take();
                    let mut state = model.arrangement;
                    if *state.peek() != arrangement {
                        state.set(arrangement);
                    }
                }
                Some(Err(error)) if said.borrow().as_deref() != Some(error.as_str()) => {
                    host.say(
                        LogLevel::Warn,
                        &format!("top-bar: the layout in bingux.toml is not used: {error}"),
                    );
                    *said.borrow_mut() = Some(error);
                }
                Some(Err(_)) | None => {}
            }
            for update in feed.drain() {
                crate::sources::apply(&hub, update);
            }
            plugin.refresh_tip();
        }
    };
    // The two timers the QML has: the chart's end moves every two seconds, and the Services page reads again every ten.
    {
        let plugin_tick = plugin.clone();
        host.every(desk::TICK_MS, move |_| plugin_tick.tick_desk())?;
        let plugin = plugin.clone();
        host.every(desk::SERVICES_MS, move |_| plugin.refresh_services())?;
    }
    {
        let (count, open) = (model.notifications, model.open);
        let for_count = plugin.clone();
        host.on_event(events::COUNT, move |args| {
            if let Some(number) = events::count_of(args) {
                let mut count = count;
                let pulse = count.peek().1;
                count.set((number, pulse));
                for_count.refresh_tip();
            }
            Ok(())
        })?;
        host.on_event(events::ARCHIVED, move |_| {
            let mut count = count;
            let (number, pulse) = *count.peek();
            count.set((number, pulse + 1));
            Ok(())
        })?;
        let for_opened = plugin.clone();
        panels::listen(&host, "top-bar", is_own, move |panel| {
            for_opened.popups.close();
            for_opened.close_menu();
            let mut open = open;
            open.set(panel_named(panel).into_iter().collect());
        });
        host.on_event(panels::CLOSED, move |args| {
            if panels::panel_of(args).is_some_and(|panel| !is_own(panel)) {
                let mut open = open;
                open.set(Vec::new());
            }
            Ok(())
        })?;
    }
    {
        let for_export = plugin.clone();
        host.export("top-bar::panel", move |args| {
            let text = |at: usize| match args.get(at) {
                Some(Val::Text(text)) => text.clone(),
                _ => String::new(),
            };
            let (name, action) = (text(0), text(1));
            let answer = match for_export.panel_call(&name, &action) {
                Ok(open) if action == "status" => serde_json::json!({ "open": open }),
                Ok(open) => serde_json::json!({ "ok": true, "open": open }),
                Err(error) => serde_json::json!({ "ok": false, "error": error }),
            };
            Ok(Val::Text(answer.to_string()))
        })?;
    }
    {
        let for_privacy = plugin.clone();
        host.export("top-bar::privacy", move |_| {
            Ok(Val::Text(
                for_privacy.hub.model.privacy.peek().status().to_string(),
            ))
        })?;
    }
    {
        let for_list = plugin.clone();
        host.export("top-bar::keyboard", move |_| {
            Ok(Val::Text(
                for_list.hub.model.keyboard.peek().answer().to_string(),
            ))
        })?;
        let for_select = plugin.clone();
        host.export("top-bar::keyboard-select", move |args| {
            let kind = bingux_shell_host::args::text_or_empty(args, 0);
            let id = bingux_shell_host::args::text_or_empty(args, 1);
            let answer = match for_select.select_layout(&kind, &id) {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => serde_json::json!({ "ok": false, "error": error }),
            };
            Ok(Val::Text(answer.to_string()))
        })?;
    }
    let started = bingux_shell_host::start(g, move |shell| {
        shell.bind(&wake);
        shell.on_wake(take);
        // Whatever the workers made before the shell existed.
        wake.wake();
        let mut spec = SurfaceSpec::new(
            "bingux-top-bar",
            Band::Top,
            Anchor::TOP_BAR,
            Size {
                width: 0,
                height: BAR_HEIGHT,
            },
        );
        spec.exclusive = Some(Edge::Top);
        spec.outputs = Outputs::Primary;
        spec.inset = true;
        let followed = Rc::clone(&plugin);
        let host_log = plugin.host.clone();
        let plugin = Rc::clone(&plugin);
        let factory = Box::new(move |attach: &Attach| -> Box<dyn Content> {
            *plugin.output.borrow_mut() = attach.output.connector.clone();
            let insets = attach.handle.output_insets(&attach.output.connector);
            plugin.origin.set((attach.tile.x, attach.tile.y));
            plugin.bar_width.set(attach.tile.width as f32);
            plugin.popups.place(Place {
                handle: attach.handle.clone(),
                connector: attach.output.connector.clone(),
                output: Rect::new(
                    attach.output.x,
                    attach.output.y,
                    attach.output.width,
                    attach.output.height,
                ),
            });
            plugin.tooltips.place(Place {
                handle: attach.handle.clone(),
                connector: attach.output.connector.clone(),
                output: Rect::new(
                    attach.output.x,
                    attach.output.y,
                    attach.output.width,
                    attach.output.height,
                ),
            });
            let width = attach.tile.width as f32;
            let shape = Shared::new(Shape {
                width,
                join: join_of(insets),
                flat: !attach.handle.caps().program,
            });
            *plugin.shape.borrow_mut() = Some(shape.clone());
            let ctx = ctx.clone();
            let reader = shape.clone();
            let popups = EmbedPopups::new(
                attach.handle.clone(),
                menu_look,
                Some(popups::card_motion()),
            );
            let mut content = EmbedContent::new(
                move || {
                    let shape = reader.use_value();
                    let bar = Bar {
                        ctx: ctx.clone(),
                        width: shape.width,
                        join: shape.join,
                    }
                    .into_element();
                    // Opaque surfaces when the renderer cannot blur: the QML bar turns the glass off with `softwareRendering`.
                    if shape.flat {
                        flat_desktop_scope(bar).into_element()
                    } else {
                        desktop_scope(bar).into_element()
                    }
                },
                (width, BAR_HEIGHT as f32),
                attach.output.scale,
                Appearance::default(),
            );
            // The blur behind the bar is a look of its node, kept in step with the appearance and the renderer.
            content.follow_look(bar_look);
            // The tray items answer the middle and right buttons, and the metrics readout the right one.
            content.forward_secondary_buttons(true);
            popups.bind(content.id(), attach);
            content
                .root_mut()
                .set_popup_backend(Rc::new(popups.clone()));
            content.tidy(&popups);
            Box::new(Sized {
                inner: content,
                shape,
                plugin: Rc::clone(&plugin),
            })
        });
        shell.add_surface(spec, factory);
        // A sidebar beside the bar narrows it and shortens its divider; the host moves the node, this plugin tells the tree.
        if let Err(error) =
            bingux_shell_host::inset::follow(g, shell.handle(), move |connector, insets| {
                followed.inset_changed(connector, insets);
            })
        {
            host_log.say(
                LogLevel::Warn,
                &format!("top-bar: the sidebar's insets are not followed: {error}"),
            );
        }
    });
    host.say(
        LogLevel::Info,
        &format!(
            "top-bar: init took {:.1} ms",
            began.elapsed().as_secs_f64() * 1000.0
        ),
    );
    started
}

/// What the bar's tree reads of its place.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    width: f32,
    join: Join,
    /// Whether the renderer cannot blur, so the bar is opaque.
    flat: bool,
}

/// The look of the bar's node: square corners, and the blur behind it (`StatusBar.qml`: a `BackgroundEffect` on the bar's
/// translucent fill, which the picture holds) unless the renderer cannot draw one or the user asked for opaque surfaces. It is the
/// blur every card of the shell asks for.
fn bar_look(appearance: &Appearance, caps: &bingux_shell_host::Caps) -> Look {
    Look {
        blur: (!menu_tokens(appearance, caps).reduce_transparency).then(Blur::default),
        ..Look::default()
    }
}

/// The divider's ends: stopped short of a sidebar by its corner join, and hidden under a sidebar along the top.
fn join_of(insets: bingux_shell_host::Insets) -> Join {
    let corner = insets.corner as f32;
    Join {
        left: if insets.left > 0 { corner } else { 0.0 },
        right: if insets.right > 0 { corner } else { 0.0 },
        covered: insets.top > 0,
    }
}

/// The bar's root, which tells the tree how wide the node is when the host resizes it.
struct Sized {
    inner: EmbedContent,
    shape: Shared<Shape>,
    plugin: Rc<Plugin>,
}

impl Content for Sized {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &bingux_shell_host::Caps) {
        self.plugin.bar_width.set(width as f32);
        self.shape.set(Shape {
            width: width as f32,
            flat: !caps.program,
            ..self.shape.get()
        });
        self.inner.resize(width, height, scale, caps);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn input(&mut self, input: &bingux_shell_host::Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: std::time::Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<std::time::Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut bingux_shell_host::Frame) -> bingux_shell_host::Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> bingux_shell_host::Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn output_changed(&mut self, output: &bingux_shell_host::OutputInfo) {
        self.inner.output_changed(output);
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: bingux_shell_host::Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}

/// The panel a `bingux.panel.opened` names, if the bar has a selected look for it.
fn panel_named(name: &str) -> Option<Panel> {
    match name {
        "calendar" => Some(Panel::Calendar),
        "metrics" => Some(Panel::Metrics),
        "keyboard" => Some(Panel::Keyboard),
        "overflow" => Some(Panel::Overflow),
        "notifications" => Some(Panel::Notifications),
        "controls" => Some(Panel::Controls),
        "workspaces" => Some(Panel::Workspaces),
        _ => None,
    }
}

#[allow(dead_code)]
fn unused(_: Val) {}
