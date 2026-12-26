//! What the system and calendar panes show, as state the roots read.
//!
//! Every value the monitor and the calendar take from a helper or another process is a plain struct here, held in a global
//! [`State`] of the plugin's thread. The roots of one plugin share these states: a write from a data source, a timer or an
//! event repaints every root that read it. [`Hub`] is the one place that writes them and wakes the shell.

use bingux_shell_host::LateWaker;
use bingux_ui::embed::view::State;

use bingux_statusd_client::metrics::Metrics;
use bingux_statusd_client::monitor::Monitor;

/// What the metrics popup's Services page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServicesView {
    pub scope: crate::services::Scope,
    pub units: Vec<crate::services::Unit>,
    /// The list could not be read: a message takes the table's place.
    pub read_failed: bool,
    /// The last action failed: what it says and the line after it.
    pub action_error: String,
    pub action_detail: String,
    /// The confirmation of the last action that worked.
    pub status: String,
}

/// Every state the monitor and the calendar read.
#[derive(Clone, Copy)]
pub struct Model {
    pub metrics_view: State<crate::ui::metrics::View>,
    pub services: State<ServicesView>,
    /// What the last process action said (the line under the Processes table).
    pub process_note: State<String>,
    pub calendar: State<crate::calendar_state::View>,
    pub metrics: State<Metrics>,
    /// The monitors the metrics pill shows.
    pub monitors: State<Vec<Monitor>>,
    /// The installed applications, for the icon and name a process shows.
    pub applications: State<crate::applications::Applications>,
}

impl Model {
    /// The states, made on the plugin's thread.
    pub fn new(monitors: Vec<Monitor>) -> Self {
        Self {
            calendar: State::create_global(crate::calendar_state::View::opened(
                0,
                crate::calendar_state::Source::default(),
            )),
            metrics_view: State::create_global(crate::ui::metrics::View::default()),
            services: State::create_global(ServicesView::default()),
            process_note: State::create_global(String::new()),
            metrics: State::create_global(Metrics::default()),
            monitors: State::create_global(monitors),
            applications: State::create_global(crate::applications::Applications::default()),
        }
    }
}

/// The model, and the way to wake the shell after a write: what every data source holds.
#[derive(Clone)]
pub struct Hub {
    pub model: Model,
    wake: LateWaker,
}

impl Hub {
    /// `wake` is the late waker the plugin binds to its shell (`Shell::bind`).
    pub fn new(model: Model, wake: LateWaker) -> Self {
        Self { model, wake }
    }

    /// Asks the shell for a turn: the roots read what was written.
    pub fn wake(&self) {
        self.wake.wake();
    }
}
