//! The monitor and the calendar as bingux-ui components, shared by the plugins that show them (the top bar's popups and the
//! sidebar's panes).
//!
//! What a click or a hover asks for goes out through [`Actions`], so the views know nothing of the host, the compositor or a
//! service, and the tests give them a recording stand-in.

pub mod calendar;
pub mod metrics;
pub mod overview;
pub mod process_table;
pub mod services;
pub mod state_message;

use std::rc::Rc;

use bingux_shell_host::tooltip::Bubble;
use bingux_ui::desktop::{AnchorRect, TooltipDetail};

use crate::model::Model;

/// A tooltip's content.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tip {
    pub text: String,
    pub supporting: String,
    pub details: Vec<TooltipDetail>,
    /// The widest the bubble gets, when it is not the usual 320 px.
    pub max_width: Option<f32>,
    /// How long the bubble stays up while the pointer rests; none leaves it up.
    pub timeout: Option<std::time::Duration>,
    /// The bubble goes above its control (centred, 3 px clear of it) rather than under it.
    pub above: bool,
}

impl Tip {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn supporting(mut self, supporting: impl Into<String>) -> Self {
        self.supporting = supporting.into();
        self
    }

    pub fn details(mut self, details: Vec<TooltipDetail>) -> Self {
        self.details = details;
        self
    }

    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = Some(max_width);
        self
    }

    pub fn timeout(mut self, timeout: Option<std::time::Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn above(mut self) -> Self {
        self.above = true;
        self
    }

    /// What the bubble says.
    pub fn bubble(&self) -> Bubble {
        Bubble {
            text: self.text.clone(),
            supporting: self.supporting.clone(),
            details: self.details.clone(),
            max_width: self.max_width,
        }
    }
}

/// What the calendar asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum CalendarCommand {
    /// A day was clicked.
    Choose(bingux_ui::calendar::Date),
    /// An arrow: the previous (`-1`) or next period.
    Shift(i32),
    /// The keyboard moved the selected day.
    Select(bingux_ui::calendar::Date),
    /// Page Up or Page Down in the grid: that many months on (negative: back).
    ShiftMonth(i32),
    Today,
    /// The heading: a broader period.
    Broaden,
    /// Escape: one period level back.
    Back,
    /// A cell of the period picker: the year and (at the months level) the month, 0 to 11.
    Period(i32, u8),
    /// Open the calendar application.
    OpenApp,
    /// Open one event in the calendar application.
    OpenEvent(crate::calendar::Event),
}

/// What the metrics views ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum MetricsCommand {
    Page(metrics::Page),
    /// The 5 minute range (`true`) or the minute.
    Range(bool),
    /// Show or hide a monitor in the bar's pill.
    Show(bingux_statusd_client::monitor::Monitor, bool),
    /// Do something to the selected processes, named by pid and start time.
    Process(
        crate::process_action::Action,
        Vec<crate::process_action::Target>,
    ),
}

/// What the Services page asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum ServicesCommand {
    /// The User or System switch.
    Scope(crate::services::Scope),
    /// Read the list again (Try again).
    Refresh,
    /// Start, stop or restart these units.
    Act(crate::services::Action, Vec<String>),
}

/// What the views ask of the plugin that shows them.
pub trait Actions {
    /// The pointer reached a row of a table (its key, where it is in the view, and what its tooltip says), or left it (`None`).
    fn row_tip(&self, row: Option<(String, AnchorRect, Tip)>);
    /// The metrics views were used.
    fn metrics(&self, command: MetricsCommand);
    /// The Services page was used.
    fn services(&self, command: ServicesCommand);
    /// The calendar was used.
    fn calendar(&self, command: CalendarCommand);
}

/// What a view reads and calls.
#[derive(Clone)]
pub struct Ctx {
    inner: Rc<Inner>,
}

struct Inner {
    model: Model,
    actions: Rc<dyn Actions>,
}

impl PartialEq for Ctx {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Ctx {
    pub fn new(model: Model, actions: Rc<dyn Actions>) -> Self {
        Self {
            inner: Rc::new(Inner { model, actions }),
        }
    }

    pub fn model(&self) -> Model {
        self.inner.model
    }

    pub fn actions(&self) -> &Rc<dyn Actions> {
        &self.inner.actions
    }
}
