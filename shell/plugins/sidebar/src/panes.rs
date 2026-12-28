//! The System and Calendar panels: the views the top bar's popups use (`bingux-shell-panes`), over a [`Desk`] of the sidebar's
//! own that is made when one of the two is first shown.
//!
//! The desk's workers (the metrics feed, the calendar service, the service lister) start with it; until then the sidebar reads
//! nothing it does not show. The chosen range of the monitor is kept in `sidebar-system.ini` (`SidebarMonitor.qml`).

use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use bingux_shell_host::LateWaker;
use bingux_shell_host::Say;
use bingux_shell_panes::desk::{self, Desk};
use bingux_shell_panes::model::{Hub, Model};
use bingux_shell_panes::tooltip::{Place, Tooltips};
use bingux_shell_panes::ui::calendar::Calendar;
use bingux_shell_panes::ui::metrics::{MetricsPopup, View};
use bingux_shell_panes::ui::{Actions, CalendarCommand, Ctx, MetricsCommand, ServicesCommand, Tip};
use bingux_statusd_client::monitor::DEFAULT_MONITORS;
use bingux_statusd_client::preferences;
use bingux_ui::desktop::AnchorRect;
use bingux_ui::embed::view::*;
use gnoblin::{Host, LogLevel};

use crate::core::Parts;
use crate::ini::{self, Ini};
use crate::store::Store;

/// The file.
pub fn system_file() -> PathBuf {
    ini::config_dir().join("sidebar-system.ini")
}

/// The desk, once the first of the two panels has been shown.
type Slot = Rc<OnceCell<Rc<Desk>>>;

/// A timer of the monitor: how often it runs, in ms, and what it does to the desk.
type Timer = (u32, fn(&Desk));

/// What the panels' views ask of the sidebar.
struct Link {
    desk: Slot,
    host: Host,
    store: Rc<Store>,
    system: RefCell<Ini>,
    /// The tooltip card of the rows of a table, keyed by the row.
    tooltips: Tooltips<String>,
    /// Where the panel is in its output, once its surface exists.
    parts: Rc<OnceCell<Rc<Parts>>>,
}

impl Actions for Link {
    /// A row of a table was entered or left: its words show in a card of their own, which the panel's edge does not cut.
    fn row_tip(&self, row: Option<(String, AnchorRect, Tip)>) {
        let Some((key, anchor, tip)) = row else {
            if let Some(key) = self.tooltips.watching() {
                self.tooltips.release(key);
            }
            return;
        };
        // The row is in the panel's pixels; the card is placed in the output's.
        let Some(parts) = self.parts.get() else {
            return;
        };
        let (x, y) = parts.panel_origin.get();
        let anchor = AnchorRect {
            x: anchor.x + x as f32,
            y: anchor.y + y as f32,
            ..anchor
        };
        self.tooltips.request(key, anchor, tip);
    }

    fn metrics(&self, command: MetricsCommand) {
        let Some(desk) = self.desk.get() else {
            return;
        };
        let range = match &command {
            MetricsCommand::Range(long) => Some(*long),
            _ => None,
        };
        let host = self.host.clone();
        desk.metrics_command(command, move |problem| {
            host.say(LogLevel::Warn, &format!("sidebar: {problem}"));
        });
        if let Some(long) = range {
            let mut system = self.system.borrow_mut();
            system.set("range", if long { "5m" } else { "1m" });
            self.store.write(system_file(), system.clone());
        }
    }

    fn services(&self, command: ServicesCommand) {
        if let Some(desk) = self.desk.get() {
            desk.services_command(command);
        }
    }

    fn calendar(&self, command: CalendarCommand) {
        if let Some(desk) = self.desk.get()
            && let Some(launch) = desk.calendar_command(command)
        {
            desk::launch_calendar(&self.host, "sidebar", launch);
        }
    }
}

/// What the views of the two panels are made with, and the desk behind them.
pub struct Panes {
    desk: Slot,
    model: Model,
    ctx: Ctx,
    host: Host,
    wake: LateWaker,
    monitors_file: Option<PathBuf>,
    me: Weak<Panes>,
    tooltips: Tooltips<String>,
    parts: Rc<OnceCell<Rc<Parts>>>,
}

impl Panes {
    /// The states and the context of the views. Nothing runs until [`Panes::ensure`].
    pub fn new(host: &Host, wake: &LateWaker, store: Rc<Store>) -> Rc<Self> {
        let monitors_file = std::env::var("HOME")
            .ok()
            .filter(|home| !home.is_empty())
            .map(|home| preferences::location(&home));
        let monitors = monitors_file
            .as_deref()
            .map_or_else(|| DEFAULT_MONITORS.to_vec(), preferences::load);
        let model = Model::new(monitors);
        let system = Ini::load(&system_file());
        let mut view = model.metrics_view;
        view.set(View {
            long: system.get("range") == Some("5m"),
            ..View::default()
        });
        let desk = Slot::default();
        let tooltips = Tooltips::new(host.clone(), "sidebar");
        let parts = Rc::new(OnceCell::new());
        let link = Link {
            desk: Rc::clone(&desk),
            host: host.clone(),
            store,
            system: RefCell::new(system),
            tooltips: tooltips.clone(),
            parts: Rc::clone(&parts),
        };
        let ctx = Ctx::new(model, Rc::new(link));
        Rc::new_cyclic(|me| Self {
            desk,
            model,
            ctx,
            host: host.clone(),
            wake: wake.clone(),
            monitors_file,
            me: me.clone(),
            tooltips,
            parts,
        })
    }

    /// Starts the workers and the timers the first time a panel is shown.
    pub fn ensure(&self) {
        if self.desk.get().is_some() {
            return;
        }
        let desk = Rc::new(Desk::start(
            Hub::new(self.model, self.wake.clone()),
            self.monitors_file.clone(),
            &self.wake,
        ));
        desk.open_calendar(desk::now_ms());
        let _ = self.desk.set(Rc::clone(&desk));
        // The timers the QML has: the chart's end moves every two seconds, the Services page reads again every ten, and the
        // calendar looks for a new day every thirty.
        let timers: [Timer; 3] = [
            (desk::TICK_MS, |desk| desk.tick(desk::now_ms())),
            (desk::SERVICES_MS, |desk| desk.refresh_services(true)),
            (desk::ROLLOVER_MS, |desk| desk.roll_over(desk::now_ms())),
        ];
        for (every, run) in timers {
            let desk = Rc::clone(&desk);
            if let Err(error) = self.host.every(every, move |_| run(&desk)) {
                self.host.say(
                    LogLevel::Warn,
                    &format!("sidebar: a timer of the monitor could not be armed: {error}"),
                );
            }
        }
    }

    /// Takes what the workers made. A confirmation of a service action goes by itself, so one more look is asked for when it is
    /// due.
    pub fn drain(&self) {
        let Some(desk) = self.desk.get() else {
            return;
        };
        if desk.drain(desk::now_ms()).confirmed {
            let me = self.me.clone();
            let _ = self
                .host
                .after(desk::STATUS_SHOWN.as_millis() as u32 + 20, move |_| {
                    if let Some(panes) = me.upgrade() {
                        panes.drain();
                    }
                });
        }
    }

    pub fn ctx(&self) -> &Ctx {
        &self.ctx
    }

    /// The panel's surface exists on an output: the tooltip card is placed in it.
    pub fn attached(&self, place: Place, parts: Rc<Parts>) {
        self.tooltips.place(place);
        let _ = self.parts.set(parts);
    }

    /// The rows are gone from under the pointer: no tooltip stays.
    pub fn rows_gone(&self) {
        self.tooltips.clear();
    }
}

/// The System panel (`SidebarMonitor.qml`): the metrics popup's performance page, filling the panel.
#[derive(Clone, PartialEq)]
pub struct MonitorPane {
    pub ctx: Ctx,
}

impl Component for MonitorPane {
    fn render(&self) -> impl IntoElement {
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .child(MetricsPopup {
                ctx: self.ctx.clone(),
            })
    }
}

/// The Calendar panel (`SidebarCalendar.qml`): the calendar popup's body in a scrolling box, 8 px from the viewport's sides.
#[derive(Clone, PartialEq)]
pub struct CalendarPane {
    pub ctx: Ctx,
}

impl Component for CalendarPane {
    fn render(&self) -> impl IntoElement {
        ScrollView::new()
            .width(Size::fill())
            .height(Size::fill())
            .child(rect().width(Size::fill()).padding(8.0).child(Calendar {
                ctx: self.ctx.clone(),
            }))
    }
}
