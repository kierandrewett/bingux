//! What the bar and its popups are drawn with: bingux-ui components wired to the [`Model`] and to the [`Actions`] the plugin
//! answers with.
//!
//! The roots are separate (the bar, the calendar, each menu) and share what they read through the model's global states.
//! What a click or a hover asks for goes out through [`Actions`], so the views know nothing of the host, the compositor or a
//! service, and the tests give them a recording stand-in.

pub mod bar;
pub mod menus;
pub mod widths;

use std::rc::Rc;

use bingux_ui::desktop::AnchorRect;

use crate::config::Config;
use crate::model::Model;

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
    Workspaces,
    Capture,
    Privacy(usize),
    Tray(String),
    /// A row of a table in a popup, by its key: the tooltip is the row's own words, asked for through [`Actions::row_tip`].
    Row(String),
}

/// What the views ask of the plugin. Every anchor is in the coordinates of the surface the view is drawn on.
pub trait Actions: bingux_shell_panes::ui::Actions {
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
    /// A tray item was clicked.
    fn tray_click(&self, key: &str, click: TrayClick);
    /// An entry of a tray item's menu was chosen (`id` is the entry's, as the item numbers them).
    fn tray_menu_event(&self, key: &str, id: i32, event: bingux_sni::MenuEvent);
    /// A layout of the keyboard menu was chosen (an index into the sources).
    fn select_keyboard(&self, index: usize);
    /// A workspace of the workspace button's list was chosen: the compositor shows it (`WorkspaceState.switchTo`).
    fn select_workspace(&self, id: &str);
    /// The wheel turned over a tray item (`delta` is up positive).
    fn tray_scroll(&self, key: &str, delta: f64);
    /// The wheel turned over the sound icon of the controls pill: the volume steps.
    fn volume(&self, delta: f64);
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
    /// What the shared monitor and calendar views read.
    panes: bingux_shell_panes::ui::Ctx,
}

impl PartialEq for Ctx {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Ctx {
    pub fn new(model: Model, actions: Rc<dyn Actions>, config: Config) -> Self {
        let panes = bingux_shell_panes::ui::Ctx::new(model.panes, Rc::clone(&actions) as _);
        Self {
            inner: Rc::new(Inner {
                model,
                actions,
                config,
                panes,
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

    /// The context of the shared monitor and calendar views.
    pub fn panes(&self) -> &bingux_shell_panes::ui::Ctx {
        &self.inner.panes
    }
}
