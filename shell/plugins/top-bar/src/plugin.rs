//! The plugin: the bar surface on the primary output, the data that feeds it and the answers to what it asks.
//!
//! The bar is drawn on one output only, the one the QML bar picks (`design/shell.md`, "Decisions"). Its popups are other
//! plugins' business (Control Centre, notification history, search) or this one's (calendar, menus), and a bar control asks for
//! them through plugin events ([`crate::events`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use bingux_shell_host::embed::{EmbedContent, EmbedPopups, menu_look};
use bingux_shell_host::{
    Anchor, Attach, Band, Content, Edge, LateWaker, Outputs, Rect, Size, SurfaceSpec,
};
use bingux_ui::desktop::{AnchorRect, desktop_scope};
use bingux_ui::embed::view::*;
use bingux_ui::embed::{Appearance, Shared};
use gnoblin::services::Val;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::calendar_state::View;
use crate::clock;
use crate::config::Config;
use crate::events::{self, Action};
use crate::layout;
use crate::model::{BarMenu, Hub, Model, Panel};
use crate::popups::{self, Card, Notify, Place, Popups};
use crate::tooltip::Tooltips;
use crate::ui::bar::{Bar, Join};
use crate::ui::menus::MenuKind;
use crate::ui::{Actions, CalendarCommand, Ctx, Slot, TrayClick};
use crate::words;

/// How long the confirmation of a finished service action stays on the Services page.
const STATUS_SHOWN: std::time::Duration = std::time::Duration::from_secs(4);

/// The bar's height, `Theme.barHeight`.
pub const BAR_HEIGHT: u32 = 32;

/// What the bar's controls ask for, answered with plugin events.
pub struct Plugin {
    host: Host,
    me: std::rc::Weak<Plugin>,
    hub: Hub,
    areas: RefCell<HashMap<Slot, AnchorRect>>,
    output: RefCell<String>,
    /// The bar's top left in global logical pixels.
    origin: std::cell::Cell<(f64, f64)>,
    tooltips: Tooltips,
    popups: Rc<Popups>,
    calendar: crate::calendar::Handle,
    store: RefCell<crate::calendar::Store>,
    ctx: RefCell<Option<Ctx>>,
    bar_width: std::cell::Cell<f32>,
    /// What the bar's tree reads of its place: its width and what a sidebar beside it does to its divider.
    shape: RefCell<Option<Shared<Shape>>>,
    tray: crate::tray::Handle,
    /// Where the monitor choices are kept (`monitors.ini`), if there is a home directory.
    monitors_file: Option<std::path::PathBuf>,
    services: crate::services::Handle,
    process_actions: crate::process_action::Handle,
    /// The desktop entries, once the worker has read them.
    applications: std::sync::mpsc::Receiver<Vec<bingux_ui::platform::apps::DesktopEntry>>,
    /// When the confirmation of a finished action goes (four seconds after it came).
    status_until: std::cell::Cell<Option<std::time::Instant>>,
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
        let tooltips = Tooltips::new(host.clone(), hub.model);
        let (host_for_notify, hub_model) = (host.clone(), hub.model);
        Rc::new_cyclic(|me| Self {
            host,
            me: me.clone(),
            hub,
            tooltips,
            calendar: crate::calendar::start(wake),
            store: RefCell::default(),
            popups: Popups::new(Rc::new(Notifier {
                host: host_for_notify,
                model: hub_model,
            })),
            ctx: RefCell::default(),
            bar_width: std::cell::Cell::default(),
            shape: RefCell::default(),
            tray: crate::tray::start(wake),
            monitors_file,
            services: crate::services::start(wake),
            process_actions: crate::process_action::start(wake),
            applications: crate::applications::start(wake),
            status_until: std::cell::Cell::default(),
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
                Message::Trouble(text) => self
                    .host
                    .log_at(LogLevel::Warn, &format!("top-bar: {text}")),
                Message::MenuFailed { key } => {
                    self.host.log_at(
                        LogLevel::Warn,
                        &format!("top-bar: the menu of {key} could not be read"),
                    );
                }
            }
        }
    }

    /// Asks for the service list again when the Services page is the one showing.
    pub fn refresh_services(&self) {
        let view = *self.hub.model.metrics_view.peek();
        if self.popups.is_open(Panel::Metrics) && view.page == crate::ui::metrics::Page::Services {
            let scope = self.hub.model.services.peek().scope;
            self.services.send(crate::services::Request::List(scope));
        }
    }

    /// Takes what the services worker found, and drops a confirmation that has been up four seconds.
    pub fn drain_services(&self) {
        use crate::services::{Message, Request};
        let mut state = self.hub.model.services;
        let mut view = state.peek().clone();
        let mut changed = false;
        if self
            .status_until
            .get()
            .is_some_and(|until| until <= std::time::Instant::now())
        {
            self.status_until.set(None);
            view.status.clear();
            changed = true;
        }
        let mut confirmed = false;
        for message in self.services.drain() {
            changed = true;
            match message {
                Message::Listed(scope, result) if scope == view.scope => match result {
                    Some(units) => {
                        view.units = units;
                        view.read_failed = false;
                    }
                    None => view.read_failed = true,
                },
                Message::Listed(..) => {}
                Message::Acted {
                    scope,
                    action,
                    units,
                    ok,
                } => {
                    let subject = match units.as_slice() {
                        [one] => one.clone(),
                        many => format!("{} services", many.len()),
                    };
                    if ok {
                        view.status = format!("{} {subject}", action.done());
                        self.status_until
                            .set(Some(std::time::Instant::now() + STATUS_SHOWN));
                        confirmed = true;
                    } else {
                        view.action_error = format!("Could not {} {subject}.", action.verb());
                        view.action_detail = if scope == crate::services::Scope::System {
                            "Changing system services needs administrator permission.".to_owned()
                        } else {
                            "Check the service and try again.".to_owned()
                        };
                    }
                    self.services.send(Request::List(view.scope));
                }
            }
        }
        if changed {
            state.set(view);
            self.hub.wake();
        }
        if confirmed {
            // The confirmation goes by itself: one timer, set when it appears.
            let me = self.me.clone();
            let _ = self
                .host
                .after(STATUS_SHOWN.as_millis() as u32 + 20, move |_| {
                    if let Some(plugin) = me.upgrade() {
                        plugin.drain_services();
                    }
                });
        }
    }

    /// Takes what the process helper said.
    pub fn drain_process_actions(&self) {
        for said in self.process_actions.drain() {
            let mut note = self.hub.model.process_note;
            note.set(said);
            self.hub.wake();
        }
    }

    /// Takes the desktop entries the worker read, for the icons and names of the Processes page.
    pub fn drain_applications(&self) {
        for entries in self.applications.try_iter() {
            let mut state = self.hub.model.applications;
            state.set(crate::applications::Applications::new(&entries));
            self.hub.wake();
        }
    }

    /// Takes what the calendar worker found.
    pub fn drain_calendar(&self) {
        use crate::calendar::Message;
        let mut changed = false;
        let mut view = self.hub.model.calendar.peek().clone();
        for message in self.calendar.drain() {
            changed = true;
            match message {
                Message::Available(available) => view.source.available = available,
                Message::Updated(list) => self.store.borrow_mut().update(&list),
                Message::Removed(ids) => {
                    for id in ids {
                        self.store.borrow_mut().remove_prefix(&id);
                    }
                }
                Message::Disappeared(prefix) => self.store.borrow_mut().remove_prefix(&prefix),
                Message::Loaded => {
                    view.source.loading = false;
                    view.source.error = false;
                }
                Message::Failed => {
                    view.source.loading = false;
                    view.source.error = true;
                }
            }
        }
        if changed {
            self.refresh_events(&mut view);
            let mut state = self.hub.model.calendar;
            state.set(view);
            self.hub.wake();
        }
    }

    fn refresh_events(&self, view: &mut View) {
        let (since, until) = view.range();
        view.events = self.store.borrow().within(since, until);
    }

    /// Asks the service for the month on show.
    fn ask_range(&self, view: &mut View) {
        let (since, until) = view.range();
        view.source.loading = self.calendar.set_range(since, until);
        self.refresh_events(view);
    }

    fn calendar_command(&self, command: CalendarCommand) {
        let mut state = self.hub.model.calendar;
        let mut view = state.peek().clone();
        let month = view.month();
        match command {
            CalendarCommand::Choose(date) => view.choose(date),
            CalendarCommand::Shift(direction) => view.shift_period(direction),
            CalendarCommand::Select(date) => view.select(date),
            CalendarCommand::ShiftMonth(amount) => view.shift_month(amount),
            CalendarCommand::Today => view.go_today(),
            CalendarCommand::Broaden => view.broaden(),
            CalendarCommand::Back => view.back(),
            CalendarCommand::Period(year, month) => view.choose_period(year, month),
            CalendarCommand::OpenApp => {
                self.popups.close();
                self.launch_calendar(None, None);
                return;
            }
            CalendarCommand::OpenEvent(event) => {
                self.popups.close();
                let date = crate::calendar_state::date_of(event.start);
                self.launch_calendar(Some(date), uuid_of(&event.id));
                return;
            }
        }
        if view.month() != month {
            self.ask_range(&mut view);
        }
        state.set(view);
        self.hub.wake();
    }

    /// Starts the calendar application: the default handler of `text/calendar`, GNOME Calendar when there is none.
    fn launch_calendar(&self, date: Option<bingux_ui::calendar::Date>, uuid: Option<String>) {
        let mut args: Vec<String> = Vec::new();
        if let Some(date) = date {
            args.push("--date".to_owned());
            args.push(date.iso());
        }
        if let Some(uuid) = uuid {
            args.push("--uuid".to_owned());
            args.push(uuid);
        }
        let host = self.host.clone();
        let started = self
            .host
            .command("gnome-calendar")
            .args(args)
            .on_exit(move |_, exit| {
                if !exit.success() {
                    host.log_at(LogLevel::Warn, "top-bar: the calendar could not be opened");
                }
            })
            .spawn();
        if let Err(error) = started {
            self.host.log_at(
                LogLevel::Warn,
                &format!("top-bar: the calendar could not be opened: {error}"),
            );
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
                let items = crate::ui::bar::overflowed(&ctx.model(), ctx.config().metrics, width);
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
                let size = crate::ui::metrics::size(view, room);
                Card {
                    panel: Panel::Metrics,
                    name: "metrics",
                    anchor: global,
                    size,
                    align: layout::Align::Right,
                    root: Box::new(move || {
                        popups::card(crate::ui::calendar::padded(
                            crate::ui::metrics::MetricsPopup { ctx: ctx.clone() },
                        ))
                    }),
                    keyboard: true,
                    on_escape: None,
                }
            }
            "keyboard" => {
                let mut keyboard = self.hub.model.keyboard.peek().clone();
                if !keyboard.available || keyboard.sources.is_empty() || keyboard.busy {
                    return true;
                }
                keyboard.error = false;
                self.show_menu(
                    Slot::Keyboard,
                    Panel::Keyboard,
                    MenuKind::Keyboard(keyboard),
                );
                return true;
            }
            "calendar" => {
                let now = now_ms();
                let mut view = View::opened(now, self.hub.model.calendar.peek().source);
                self.ask_range(&mut view);
                let size = crate::ui::calendar::size(&view);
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
                        popups::card(crate::ui::calendar::padded(crate::ui::calendar::Calendar {
                            ctx: ctx.clone(),
                        }))
                    }),
                    keyboard: true,
                    on_escape: Some(Rc::new(move || {
                        let level = escape_ctx.model().calendar.peek().level;
                        if level > 0 {
                            escape_ctx.actions().calendar(CalendarCommand::Back);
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
            events::REQUEST,
            &events::request(panel, Action::Toggle, anchor, &output),
        ) {
            self.host.log_at(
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
        view.page = crate::ui::metrics::Page::Usage;
        state.set(view);
        self.request("metrics", &Slot::Metrics);
    }

    fn services(&self, command: crate::ui::ServicesCommand) {
        use crate::services::Request;
        use crate::ui::ServicesCommand;
        let mut state = self.hub.model.services;
        let mut view = state.peek().clone();
        match command {
            ServicesCommand::Scope(scope) => {
                view = crate::model::ServicesView {
                    scope,
                    ..crate::model::ServicesView::default()
                };
                state.set(view);
                self.services.send(Request::List(scope));
            }
            ServicesCommand::Refresh => self.services.send(Request::List(view.scope)),
            ServicesCommand::Act(action, units) => {
                view.action_error.clear();
                view.action_detail.clear();
                view.status.clear();
                let scope = view.scope;
                state.set(view);
                self.services.send(Request::Act {
                    scope,
                    action,
                    units,
                });
            }
        }
        self.hub.wake();
    }

    fn metrics(&self, command: crate::ui::MetricsCommand) {
        use crate::ui::MetricsCommand;
        match command {
            MetricsCommand::Page(page) => {
                let mut state = self.hub.model.metrics_view;
                let mut view = *state.peek();
                view.page = page;
                state.set(view);
                self.popups
                    .resize(Panel::Metrics, |room| crate::ui::metrics::size(view, room));
                if page == crate::ui::metrics::Page::Services {
                    let scope = self.hub.model.services.peek().scope;
                    self.services.send(crate::services::Request::List(scope));
                }
            }
            MetricsCommand::Range(long) => {
                let mut state = self.hub.model.metrics_view;
                let mut view = *state.peek();
                view.long = long;
                state.set(view);
            }
            MetricsCommand::Show(monitor, on) => {
                let mut state = self.hub.model.monitors;
                let mut monitors = state.peek().clone();
                if on && !monitors.contains(&monitor) {
                    monitors.push(monitor);
                    monitors.sort();
                } else if !on && monitors.len() > 1 {
                    monitors.retain(|shown| *shown != monitor);
                }
                if let Some(path) = &self.monitors_file
                    && let Err(error) = crate::preferences::save(path, &monitors)
                {
                    self.host.log_at(
                        LogLevel::Warn,
                        &format!(
                            "top-bar: the monitor choices could not be saved to {}: {error}",
                            path.display()
                        ),
                    );
                }
                state.set(monitors);
            }
            MetricsCommand::Process(action, targets) => {
                let mut note = self.hub.model.process_note;
                note.set(String::new());
                self.process_actions.send(action, targets);
            }
        }
        self.hub.wake();
    }

    fn area(&self, slot: Slot, area: AnchorRect) {
        self.areas.borrow_mut().insert(slot, area);
    }

    fn hover(&self, slot: Slot, entered: bool) {
        if !entered {
            self.tooltips.release(slot);
            return;
        }
        let model = &self.hub.model;
        if words::suppressed(&slot, model) {
            return;
        }
        if let (Some(anchor), Some(tip)) = (self.area_of(&slot), words::tip_for(&slot, model)) {
            self.tooltips.request(slot, anchor, tip);
        }
    }

    fn row_tip(&self, row: Option<(String, AnchorRect, crate::ui::Tip)>) {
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
        // The compositor's input sources cannot be selected from a plugin yet, so a choice fails the way the QML's does when its
        // command fails: the menu opens again with the failure under the layouts.
        let _ = index;
        let mut state = self.hub.model.keyboard;
        let mut keyboard = state.peek().clone();
        keyboard.error = true;
        state.set(keyboard.clone());
        self.show_menu(
            Slot::Keyboard,
            Panel::Keyboard,
            MenuKind::Keyboard(keyboard),
        );
    }

    fn tray_scroll(&self, key: &str, delta: f64) {
        self.tray.send(crate::tray::Command::Scroll {
            key: key.to_owned(),
            delta: delta.round() as i32,
        });
    }

    fn volume(&self, _delta: f64) {}

    fn calendar(&self, command: CalendarCommand) {
        self.calendar_command(command);
    }

    fn stop_sharing(&self) {}

    fn stop_capture(&self, _hovered_since_ms: Option<i64>) {}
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
    }
}

impl Notify for Notifier {
    fn opened(&self, panel: Panel) {
        let mut open = self.model.open;
        open.set(vec![panel]);
        let _ = self
            .host
            .emit_event(events::OPENED, &[Val::Text(panel_name(panel).to_owned())]);
    }

    fn closed(&self, panel: Panel) {
        let mut open = self.model.open;
        open.set(Vec::new());
        let _ = self
            .host
            .emit_event(events::CLOSED, &[Val::Text(panel_name(panel).to_owned())]);
    }
}

/// The event id's `calendar:series:instance` form that calendar applications open by (`eventCommand`).
fn uuid_of(id: &str) -> Option<String> {
    let mut parts: Vec<&str> = id.split('\n').collect();
    if parts.len() != 3 || parts[0].is_empty() || parts[1].is_empty() {
        return None;
    }
    if parts[2].is_empty() {
        parts.pop();
    }
    Some(parts.join(":"))
}

fn place_output(popups: &Popups) -> Option<Rect> {
    popups.output()
}

/// Whether the bar owns the panel `name`.
fn is_own(name: &str) -> bool {
    matches!(
        name,
        "calendar" | "metrics" | "keyboard" | "overflow" | "tray"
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
        host.log_at(
            LogLevel::Warn,
            &format!("top-bar: the clock timer could not be armed: {error}"),
        );
    }
}

/// Runs the plugin until the compositor stops it.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let env = |name: &str| std::env::var(name).ok();
    let (mut config, problems) = Config::from_block(&g.config()?, &env);
    let monitors_file = env("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| crate::preferences::location(&home));
    if let Some(path) = &monitors_file {
        config.monitors = crate::preferences::load(path);
    }
    for problem in problems {
        host.log_at(LogLevel::Warn, &format!("top-bar: {problem}"));
    }
    let model = Model::new(&config);
    let hub = Hub::new(model);
    let wake = LateWaker::new();
    let plugin = Plugin::new(host.clone(), hub.clone(), monitors_file, &wake);
    let ctx = Ctx::new(model, plugin.clone() as Rc<dyn Actions>, config.clone());
    *plugin.ctx.borrow_mut() = Some(ctx.clone());
    tick_clock(&host, &hub, config.clock_seconds);
    // The sources keep their own bindings alive; the plugin lives as long as the generation.
    match crate::sources::start(g, &hub) {
        Ok(sources) => std::mem::forget(sources),
        Err(error) => host.log_at(
            LogLevel::Warn,
            &format!("top-bar: the services could not be read: {error}"),
        ),
    }
    let take = {
        let feed =
            crate::system::start(crate::system::Controls::from_names(&config.controls), &wake);
        let metrics = crate::metrics::start(
            crate::metrics::socket_path(std::env::var("XDG_RUNTIME_DIR").ok().as_deref()),
            &wake,
        );
        let hub = hub.clone();
        let mut ingest = crate::sources::MetricsIngest::default();
        let plugin = plugin.clone();
        // What the workers made is read when they wake the loop, never on a timer.
        move || {
            plugin.drain_tray();
            plugin.drain_applications();
            plugin.drain_calendar();
            plugin.drain_services();
            plugin.drain_process_actions();
            for update in feed.drain() {
                crate::sources::apply(&hub, update);
            }
            for message in metrics.drain() {
                ingest.apply(&hub, message, now_ms());
            }
            plugin.refresh_tip();
        }
    };
    // The two timers the QML has: the chart's end moves every two seconds, and the Services page reads again every ten.
    {
        let hub = hub.clone();
        host.every(2000, move |_| {
            crate::sources::MetricsIngest::tick(&hub, now_ms())
        })?;
        let plugin = plugin.clone();
        host.every(10_000, move |_| plugin.refresh_services())?;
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
        host.on_event(events::OPENED, move |args| {
            if let Some(panel) = events::panel_of(args)
                && !is_own(panel)
            {
                for_opened.popups.close();
                for_opened.close_menu();
                let mut open = open;
                open.set(panel_named(panel).into_iter().collect());
            }
            Ok(())
        })?;
        host.on_event(events::CLOSED, move |args| {
            if events::panel_of(args).is_some_and(|panel| !is_own(panel)) {
                let mut open = open;
                open.set(Vec::new());
            }
            Ok(())
        })?;
    }
    bingux_shell_host::start(g, move |shell| {
        hub.attach(shell.waker());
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
                    desktop_scope(
                        Bar {
                            ctx: ctx.clone(),
                            width: shape.width,
                            join: shape.join,
                        }
                        .into_element(),
                    )
                },
                (width, BAR_HEIGHT as f32),
                attach.output.scale,
                Appearance::default(),
            );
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
            host_log.log_at(
                LogLevel::Warn,
                &format!("top-bar: the sidebar's insets are not followed: {error}"),
            );
        }
    })
}

/// What the bar's tree reads of its place.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    width: f32,
    join: Join,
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
            ..self.shape.get()
        });
        self.inner.resize(width, height, scale, caps);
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
        _ => None,
    }
}

#[allow(dead_code)]
fn unused(_: Val) {}
