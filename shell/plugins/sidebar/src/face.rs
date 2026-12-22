//! What the panel's tree reads of the sidebar, and what it asks back.
//!
//! The tree is a bingux-ui root and cannot call into the controller while the controller is borrowed, so it reads a [`Face`]
//! (a value the controller writes with [`Shared::set`](bingux_ui::embed::Shared::set)) and asks through [`Actions`].

use std::rc::Rc;

use crate::geometry::Edge;
use crate::panel::Panel;

/// What the panel shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// The panel on show, `None` when the layout names no panel (`currentContent`).
    pub content: Option<Panel>,
    /// The panels the picker offers, in order (`contentTypes`).
    pub panels: Vec<Panel>,
    /// The panels that were shown while the sidebar was open, whose content is made and kept (`RetainedPanel`).
    pub loaded: Vec<Panel>,
    pub edge: Edge,
    pub menu_open: bool,
    /// The renderer draws no blur: the flat palette.
    pub flat: bool,
    /// The sidebar is open and its panel has the keyboard, so a panel focuses its first control.
    pub focus_stamp: u64,
    /// The size of the corner join where the panel meets the bar, in logical pixels: the divider starts below it.
    pub corner: u32,
    /// How far the panel is drawn along its axis, in logical pixels: the width of a side panel, the height of the top one.
    pub extent: f64,
}

impl Default for Face {
    fn default() -> Self {
        Self {
            content: Some(Panel::Terminal),
            panels: Panel::ALL.to_vec(),
            loaded: Vec::new(),
            edge: Edge::Right,
            menu_open: false,
            flat: false,
            focus_stamp: 0,
            corner: 0,
            extent: 0.0,
        }
    }
}

/// What the tree asks of the sidebar.
pub trait Actions {
    /// The picker was pressed: the content menu opens or closes at `anchor` (the picker's box in the panel's pixels).
    fn toggle_menu(&self, anchor: bingux_ui::desktop::AnchorRect);
    /// A row of the content menu chose a panel (`selectContent`).
    fn select(&self, panel: Panel);
    /// The position control chose an edge (`setEdge`).
    fn set_edge(&self, edge: Edge);
    /// The content menu closes.
    fn close_menu(&self);
    /// A task was entered in the Tasks panel (trimmed by the list; blank adds nothing).
    fn add_task(&self, text: String);
    /// A task of the Tasks panel was checked or unchecked.
    fn toggle_task(&self, index: usize);
    /// A task of the Tasks panel was deleted.
    fn remove_task(&self, index: usize);
}

/// The actions the tree holds.
pub type SharedActions = Rc<dyn Actions>;
