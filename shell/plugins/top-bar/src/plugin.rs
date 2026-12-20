//! The plugin: the bar surface on the primary output, the data that feeds it and the answers to what it asks.
//!
//! The bar is drawn on one output only, the one the QML bar picks (`design/shell.md`, "Decisions"). Its popups are other
//! plugins' business (Control Centre, notification history, search) or this one's (calendar, menus), and a bar control asks for
//! them through plugin events ([`crate::events`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{Anchor, Attach, Band, Content, Edge, Outputs, Size, SurfaceSpec};
use bingux_ui::desktop::{AnchorRect, desktop_scope};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::*;
use gnoblin::services::Val;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::clock;
use crate::config::Config;
use crate::events::{self, Action};
use crate::model::{Hub, Model, Panel};
use crate::ui::bar::Bar;
use crate::ui::{Actions, Ctx, Slot, TrayClick};

/// The bar's height, `Theme.barHeight`.
pub const BAR_HEIGHT: u32 = 32;

/// What the bar's controls ask for, answered with plugin events.
pub struct Plugin {
    host: Host,
    hub: Hub,
    areas: RefCell<HashMap<Slot, AnchorRect>>,
    output: RefCell<String>,
}

impl Plugin {
    pub fn new(host: Host, hub: Hub) -> Rc<Self> {
        Rc::new(Self {
            host,
            hub,
            areas: RefCell::default(),
            output: RefCell::default(),
        })
    }

    /// The control `slot` is at, in the surface's coordinates (the bar is at the output's origin).
    pub fn area_of(&self, slot: &Slot) -> Option<AnchorRect> {
        self.areas.borrow().get(slot).copied()
    }

    fn request(&self, panel: &str, slot: &Slot) {
        let Some(anchor) = self.area_of(slot) else {
            return;
        };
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
        let _ = customise;
        self.request("metrics", &Slot::Metrics);
    }

    fn area(&self, slot: Slot, area: AnchorRect) {
        self.areas.borrow_mut().insert(slot, area);
    }

    fn hover(&self, _slot: Slot, _entered: bool) {}

    fn tray_click(&self, _key: &str, _click: TrayClick) {}

    fn tray_scroll(&self, _key: &str, _delta: f64) {}

    fn volume(&self, _delta: f64) {}

    fn stop_sharing(&self) {}

    fn stop_capture(&self, _hovered_since_ms: Option<i64>) {}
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
    let (config, problems) = Config::from_block(&g.config()?, &env);
    for problem in problems {
        host.log_at(LogLevel::Warn, &format!("top-bar: {problem}"));
    }
    let model = Model::new(&config);
    let hub = Hub::new(model);
    let plugin = Plugin::new(host.clone(), hub.clone());
    let ctx = Ctx::new(model, plugin.clone() as Rc<dyn Actions>, config.clone());
    tick_clock(&host, &hub, config.clock_seconds);
    // The sources keep their own bindings alive; the plugin lives as long as the generation.
    match crate::sources::start(g, &hub) {
        Ok(sources) => std::mem::forget(sources),
        Err(error) => host.log_at(
            LogLevel::Warn,
            &format!("top-bar: the services could not be read: {error}"),
        ),
    }
    {
        let (count, open) = (model.notifications, model.open);
        host.on_event(events::COUNT, move |args| {
            if let Some(number) = events::count_of(args) {
                let mut count = count;
                let pulse = count.peek().1;
                count.set((number, pulse));
            }
            Ok(())
        })?;
        host.on_event(events::ARCHIVED, move |_| {
            let mut count = count;
            let (number, pulse) = *count.peek();
            count.set((number, pulse + 1));
            Ok(())
        })?;
        host.on_event(events::OPENED, move |args| {
            if let Some(panel) = events::panel_of(args) {
                let mut open = open;
                open.set(panel_named(panel).into_iter().collect());
            }
            Ok(())
        })?;
        host.on_event(events::CLOSED, move |_| {
            let mut open = open;
            open.set(Vec::new());
            Ok(())
        })?;
    }
    bingux_shell_host::start(g, move |shell| {
        hub.attach(shell.waker());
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
        let output = plugin.output.clone();
        let _ = output;
        let plugin = Rc::clone(&plugin);
        let factory = Box::new(move |attach: &Attach| -> Box<dyn Content> {
            *plugin.output.borrow_mut() = attach.output.connector.clone();
            let width = attach.output.width as f32;
            let ctx = ctx.clone();
            let content = EmbedContent::new(
                move || {
                    desktop_scope(
                        Bar {
                            ctx: ctx.clone(),
                            width,
                        }
                        .into_element(),
                    )
                },
                (width, BAR_HEIGHT as f32),
                attach.output.scale,
                Appearance::default(),
            );
            Box::new(content)
        });
        shell.add_surface(spec, factory);
    })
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
