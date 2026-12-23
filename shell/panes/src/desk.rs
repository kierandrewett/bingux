//! What feeds the monitor and the calendar, and what their commands change: the workers, the model they write and the
//! plugin-independent half of every command.
//!
//! A plugin makes one [`Desk`], gives it the late waker the workers wake it with, calls [`Desk::drain`] when it is woken and
//! [`Desk::tick`] every two seconds, and answers [`crate::ui::Actions`] with the `*_command` methods. What needs the plugin's
//! own surfaces (a popup to resize or close, a timer) is handed back as a value.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use bingux_shell_host::LateWaker;
use bingux_ui::calendar::Date;
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::platform::apps::DesktopEntry;
use gnoblin::{Host, LogLevel};

use crate::calendar_state::View;
use crate::model::{Hub, Model, ServicesView, Source};
use crate::ui::{CalendarCommand, MetricsCommand, ServicesCommand, metrics};
use crate::{calendar, metrics as feed, process_action, services};

/// How long the confirmation of a finished service action stays up.
pub const STATUS_SHOWN: Duration = Duration::from_secs(4);

/// How often the chart's end moves (`SystemMetrics.qml`).
pub const TICK_MS: u32 = 2000;

/// How often the calendar looks for a new day.
pub const ROLLOVER_MS: u32 = 30_000;

/// How often the Services page reads again while it shows.
pub const SERVICES_MS: u32 = 10_000;

/// Now, in milliseconds since the epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

/// The keyboard sources a metrics record carried and the one in use.
pub type Input = (Vec<Source>, Option<usize>);

/// What a [`Desk::drain`] found that the plugin must act on.
#[derive(Debug, Default)]
pub struct Drained {
    /// A service action was confirmed: drain again after [`STATUS_SHOWN`] so the confirmation goes.
    pub confirmed: bool,
    /// The newest keyboard sources of a record (the top bar's selector; the sidebar ignores them).
    pub input: Option<Input>,
}

/// The calendar application to start.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub date: Option<Date>,
    pub uuid: Option<String>,
}

/// The workers and what they have found.
pub struct Desk {
    hub: Hub,
    calendar: calendar::Handle,
    store: RefCell<calendar::Store>,
    services: services::Handle,
    process_actions: process_action::Handle,
    /// The desktop entries, once the worker has read them.
    applications: Receiver<Vec<DesktopEntry>>,
    metrics: feed::Feed,
    last_sampled: Cell<Option<i64>>,
    /// Where the monitor choices are kept (`monitors.ini`), if there is a home directory.
    monitors_file: Option<PathBuf>,
    /// When the confirmation of a finished action goes (four seconds after it came).
    status_until: Cell<Option<Instant>>,
}

impl Desk {
    /// Starts the workers. `wake` is what they wake the plugin's loop with.
    pub fn start(hub: Hub, monitors_file: Option<PathBuf>, wake: &LateWaker) -> Self {
        Self {
            hub,
            calendar: calendar::start(wake),
            store: RefCell::default(),
            services: services::start(wake),
            process_actions: process_action::start(wake),
            applications: crate::applications::start(wake),
            metrics: feed::start(
                feed::socket_path(std::env::var("XDG_RUNTIME_DIR").ok().as_deref()),
                wake,
            ),
            last_sampled: Cell::new(None),
            monitors_file,
            status_until: Cell::new(None),
        }
    }

    pub fn model(&self) -> Model {
        self.hub.model
    }

    /// Takes everything the workers have made and writes it to the model.
    pub fn drain(&self, now_ms: i64) -> Drained {
        self.drain_applications();
        self.drain_calendar();
        self.drain_process_actions();
        let input = self.drain_metrics(now_ms);
        Drained {
            confirmed: self.drain_services(),
            input,
        }
    }

    /// The two second tick that moves the chart's end.
    pub fn tick(&self, now_ms: i64) {
        let mut state = self.hub.model.metrics;
        let mut next = state.peek().clone();
        if next.sample.is_some() {
            next.chart_time = now_ms;
            state.set(next);
            self.hub.wake();
        }
    }

    /// The day may have changed: today moves in the calendar on show (`calendar day rollover`, every 30 s).
    pub fn roll_over(&self, now_ms: i64) {
        let mut state = self.hub.model.calendar;
        let mut view = state.peek().clone();
        if view.roll_over(now_ms) {
            state.set(view);
            self.hub.wake();
        }
    }

    /// Opens the calendar on today, asks for its month and keeps what the source last said.
    pub fn open_calendar(&self, now_ms: i64) {
        let mut state = self.hub.model.calendar;
        let mut view = View::opened(now_ms, state.peek().source);
        self.ask_range(&mut view);
        state.set(view);
        self.hub.wake();
    }

    /// Asks for the service list again; the plugin says whether the Services page is on show.
    pub fn refresh_services(&self, shown: bool) {
        let view = *self.hub.model.metrics_view.peek();
        if shown && view.page == metrics::Page::Services {
            let scope = self.hub.model.services.peek().scope;
            self.services.send(services::Request::List(scope));
        }
    }

    /// Writes the messages of the metrics worker into the model (`Metrics.qml`: `ingest`, `armFreshnessTimeout`); the keyboard
    /// sources of the newest record come back.
    fn drain_metrics(&self, now_ms: i64) -> Option<Input> {
        let mut input = None;
        for message in self.metrics.drain() {
            let mut state = self.hub.model.metrics;
            let mut next = state.peek().clone();
            match message {
                feed::Message::Down => next.available = false,
                feed::Message::Record(record) => {
                    let fresh =
                        record.sampled_at.is_none() || record.sampled_at != self.last_sampled.get();
                    if fresh {
                        self.last_sampled.set(record.sampled_at);
                        let point = feed::point_of(&record.sample, now_ms);
                        next.history = feed::append(&next.history, point);
                        next.sample = Some(record.sample.clone());
                    }
                    next.available = true;
                    next.chart_time = now_ms;
                    if record.hardware.is_some() {
                        next.hardware = record.hardware.clone();
                    }
                    if record.input.is_some() {
                        input = record.input.clone();
                    }
                }
            }
            if next != *state.peek() {
                state.set(next);
            }
            self.hub.wake();
        }
        input
    }

    /// Takes what the services worker found, and drops a confirmation that has been up four seconds; `true` when a finished
    /// action was confirmed.
    fn drain_services(&self) -> bool {
        use crate::services::{Message, Request};
        let mut state = self.hub.model.services;
        let mut view = state.peek().clone();
        let mut changed = false;
        if self
            .status_until
            .get()
            .is_some_and(|until| until <= Instant::now())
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
                        self.status_until.set(Some(Instant::now() + STATUS_SHOWN));
                        confirmed = true;
                    } else {
                        view.action_error = format!("Could not {} {subject}.", action.verb());
                        view.action_detail = if scope == services::Scope::System {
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
        confirmed
    }

    /// Takes what the process helper said.
    fn drain_process_actions(&self) {
        for said in self.process_actions.drain() {
            let mut note = self.hub.model.process_note;
            note.set(said);
            self.hub.wake();
        }
    }

    /// Takes the desktop entries the worker read, for the icons and names of the Processes page.
    fn drain_applications(&self) {
        for entries in self.applications.try_iter() {
            let mut state = self.hub.model.applications;
            state.set(crate::applications::Applications::new(&entries));
            self.hub.wake();
        }
    }

    /// Takes what the calendar worker found.
    fn drain_calendar(&self) {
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

    /// Asks the service for the month `view` shows.
    pub fn ask_range(&self, view: &mut View) {
        let (since, until) = view.range();
        view.source.loading = self.calendar.set_range(since, until);
        self.refresh_events(view);
    }

    /// Changes what the calendar shows; `Some` when the command was to start the calendar application.
    pub fn calendar_command(&self, command: CalendarCommand) -> Option<Launch> {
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
            CalendarCommand::OpenApp => return Some(Launch::default()),
            CalendarCommand::OpenEvent(event) => {
                return Some(Launch {
                    date: Some(crate::calendar_state::date_of(event.start)),
                    uuid: uuid_of(&event.id),
                });
            }
        }
        if view.month() != month {
            self.ask_range(&mut view);
        }
        state.set(view);
        self.hub.wake();
        None
    }

    /// The Services page was used.
    pub fn services_command(&self, command: ServicesCommand) {
        use crate::services::Request;
        let mut state = self.hub.model.services;
        let mut view = state.peek().clone();
        match command {
            ServicesCommand::Scope(scope) => {
                view = ServicesView {
                    scope,
                    ..ServicesView::default()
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

    /// The metrics views were used; the page that was chosen comes back, for a plugin that resizes a popup to it. `fail` is
    /// told what could not be saved.
    pub fn metrics_command(
        &self,
        command: MetricsCommand,
        fail: impl FnOnce(String),
    ) -> Option<metrics::View> {
        let mut chosen = None;
        match command {
            MetricsCommand::Page(page) => {
                let mut state = self.hub.model.metrics_view;
                let mut view = *state.peek();
                view.page = page;
                state.set(view);
                chosen = Some(view);
                if page == metrics::Page::Services {
                    let scope = self.hub.model.services.peek().scope;
                    self.services.send(services::Request::List(scope));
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
                    fail(format!(
                        "the monitor choices could not be saved to {}: {error}",
                        path.display()
                    ));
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
        chosen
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

/// Starts the calendar application: the default handler of `text/calendar`, GNOME Calendar when there is none. `who` names the
/// plugin in the log.
pub fn launch_calendar(host: &Host, who: &str, launch: Launch) {
    let mut args: Vec<String> = Vec::new();
    if let Some(date) = launch.date {
        args.push("--date".to_owned());
        args.push(date.iso());
    }
    if let Some(uuid) = launch.uuid {
        args.push("--uuid".to_owned());
        args.push(uuid);
    }
    let log = host.clone();
    let name = who.to_owned();
    let started = host
        .command("gnome-calendar")
        .args(args)
        .on_exit(move |_, exit| {
            if !exit.success() {
                log.log_at(
                    LogLevel::Warn,
                    &format!("{name}: the calendar could not be opened"),
                );
            }
        })
        .spawn();
    if let Err(error) = started {
        host.log_at(
            LogLevel::Warn,
            &format!("{who}: the calendar could not be opened: {error}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_id_becomes_the_uuid_a_calendar_opens_by() {
        assert_eq!(
            uuid_of("src\nseries\ninst").as_deref(),
            Some("src:series:inst")
        );
        assert_eq!(uuid_of("src\nseries\n").as_deref(), Some("src:series"));
        assert_eq!(uuid_of("src\n\ninst"), None);
        assert_eq!(uuid_of("one"), None);
    }
}
