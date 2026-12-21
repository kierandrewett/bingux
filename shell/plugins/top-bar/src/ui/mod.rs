//! What the bar and its popups are drawn with: bingux-ui components wired to the [`Model`] and to the [`Actions`] the plugin
//! answers with.
//!
//! The roots are separate (the bar, the calendar, each menu) and share what they read through the model's global states.
//! What a click or a hover asks for goes out through [`Actions`], so the views know nothing of the host, the compositor or a
//! service, and the tests give them a recording stand-in.

pub mod bar;
pub mod calendar;
pub mod menus;
pub mod metrics;
pub mod overview;
pub mod process_table;
pub mod services;
pub mod state_message;
pub mod widths;

use std::rc::Rc;

use bingux_ui::desktop::{AnchorRect, TooltipDetail};

use crate::config::Config;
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
}

/// Which mouse button clicked a tray item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClick {
    Primary,
    Middle,
    Secondary,
}

/// A control of the bar that owns a place on it: a tooltip's source and a popup's anchor.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Search,
    Clock,
    Metrics,
    Keyboard,
    Controls,
    Bell,
    More,
    Capture,
    Privacy(usize),
    Tray(String),
    /// A row of a table in a popup, by its key: the tooltip is the row's own words, asked for through [`Actions::row_tip`].
    Row(String),
}

/// What the calendar popup asks for.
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

/// What the metrics popup asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum MetricsCommand {
    Page(metrics::Page),
    /// The 5 minute range (`true`) or the minute.
    Range(bool),
    /// Show or hide a monitor in the bar's pill.
    Show(crate::config::Monitor, bool),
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

/// What the views ask of the plugin. Every anchor is in the coordinates of the surface the view is drawn on.
pub trait Actions {
    /// The search button was pressed.
    fn toggle_search(&self);
    /// The clock, the controls pill, the bell, the keyboard selector or More was pressed.
    fn press(&self, slot: Slot);
    /// The metrics pill was pressed: `customise` for the right click, else the performance page.
    fn metrics_page(&self, customise: bool);
    /// The control `slot` is at `area` now.
    fn area(&self, slot: Slot, area: AnchorRect);
    /// The pointer reached a control (`true`) or left it (`false`); the plugin knows what the tooltip says.
    fn hover(&self, slot: Slot, entered: bool);
    /// The pointer reached a row of a table in a popup (its key, where it is in the popup, and what its tooltip says), or left
    /// it (`None`).
    fn row_tip(&self, row: Option<(String, AnchorRect, Tip)>);
    /// A tray item was clicked.
    fn tray_click(&self, key: &str, click: TrayClick);
    /// An entry of a tray item's menu was chosen (`id` is the entry's, as the item numbers them).
    fn tray_menu_event(&self, key: &str, id: i32, event: bingux_sni::MenuEvent);
    /// A layout of the keyboard menu was chosen (an index into the sources).
    fn select_keyboard(&self, index: usize);
    /// The wheel turned over a tray item (`delta` is up positive).
    fn tray_scroll(&self, key: &str, delta: f64);
    /// The wheel turned over the sound icon of the controls pill: the volume steps.
    fn volume(&self, delta: f64);
    /// The metrics popup was used.
    fn metrics(&self, command: MetricsCommand);
    /// The Services page was used.
    fn services(&self, command: ServicesCommand);
    /// The calendar popup was used.
    fn calendar(&self, command: CalendarCommand);
    /// The screen-sharing indicator was pressed.
    fn stop_sharing(&self);
    /// The recording indicator was pressed; `hovered_since_ms` is when the pointer arrived, for a trim.
    fn stop_capture(&self, hovered_since_ms: Option<i64>);
}

/// What a view reads and calls.
#[derive(Clone)]
pub struct Ctx {
    inner: Rc<Inner>,
}

struct Inner {
    model: Model,
    actions: Rc<dyn Actions>,
    config: Config,
}

impl PartialEq for Ctx {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Ctx {
    pub fn new(model: Model, actions: Rc<dyn Actions>, config: Config) -> Self {
        Self {
            inner: Rc::new(Inner {
                model,
                actions,
                config,
            }),
        }
    }

    pub fn model(&self) -> Model {
        self.inner.model
    }

    pub fn actions(&self) -> &Rc<dyn Actions> {
        &self.inner.actions
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }
}
