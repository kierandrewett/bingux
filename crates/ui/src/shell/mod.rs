//! Window-level pieces: the window shell ([`Screen`]), header bars, window
//! controls, the navigation split view, status pages, banners, dialogs and
//! toasts. [`boundary`] says which controls belong to the chrome.

#[cfg(all(test, feature = "testing"))]
mod app_menu_tests;
pub mod back_button;
pub mod banner;
pub mod boundary;
#[cfg(test)]
mod boundary_scan_tests;
#[cfg(all(test, feature = "testing"))]
mod boundary_tests;
pub mod dialog;
pub mod form_dialog;
pub mod frame_bar;
#[cfg(all(test, feature = "testing"))]
mod frame_bar_tests;
#[cfg(all(test, feature = "testing"))]
mod header_bar_tests;
pub(crate) mod hide_clock;
pub mod menu;
#[cfg(all(test, feature = "testing"))]
mod menu_cascade_tests;
mod menu_controls;
#[cfg(all(test, feature = "testing"))]
mod menu_controls_tests;
#[cfg(all(test, feature = "testing"))]
mod menu_first_frame_tests;
pub(crate) mod menu_nav;
#[cfg(all(test, feature = "testing"))]
mod menu_over_dialog_tests;
pub(crate) mod menu_query;
pub mod navigation;
#[cfg(all(test, feature = "testing"))]
mod notice_tests;
pub mod overlays;
#[cfg(all(test, feature = "testing"))]
mod page_motion_tests;
pub mod pane_toggle;
#[cfg(test)]
mod pane_toggle_scan_tests;
#[cfg(all(test, feature = "testing"))]
pub(crate) mod pane_toggle_tests;
pub(crate) mod panel;
pub mod popover;
#[cfg(all(test, feature = "testing"))]
mod rest_fill_tests;
pub mod screen;
#[cfg(all(test, feature = "testing"))]
mod scroll_slide_tests;
pub mod sections;
pub(crate) mod sheet_gesture;
pub(crate) mod sheet_motion;
#[cfg(all(test, feature = "testing"))]
mod sheet_motion_frame_tests;
pub mod status_page;
pub(crate) mod tooltip_place;
pub(crate) mod type_ahead;
pub mod window;

pub use back_button::{BackButton, ForwardButton, history_menu, history_menu_with};
pub use banner::{Banner, BannerKind, banner};
pub use boundary::{ChromeItem, ContentItem, Region, View, ViewSwitcher, view, view_switcher};
pub use dialog::{
    CANCEL_ID, Dialog, DialogFrame, DialogIcon, DialogResponse, ResponseKind, dialog, framed_dialog,
};
pub use form_dialog::{FORM_HEIGHT, FORM_WIDTH, FormDialog, form_dialog, open_form};
pub use frame_bar::{
    FrameBar, FrameButton, FrameButtonState, FrameLayout, FrameMetrics, FramePart,
};
pub use menu::{
    MenuButton, MenuItem, app_menu_item, app_menu_items, menu_button, menu_item, menu_separator,
    submenu,
};
pub use menu_controls::{MenuControl, menu_control, menu_controls, menu_value_control};
pub use navigation::{
    NavigationSplitView, PageAction, PageHead, Profile, use_page_busy, use_page_switcher,
};
pub use overlays::{OverlayHost, Overlays, Toast, use_overlays};
pub use pane_toggle::{PaneToggle, PanelSide, pane_toggle};
pub use panel::choice_sheet;
pub use popover::{Popover, SuggestionRow, popover, suggestion_row};
pub use screen::{Pane, Screen, use_chrome_inset};
pub use status_page::{StatusPage, status_page};
#[cfg(feature = "winit")]
pub use window::with_window;
pub use window::{HeaderBar, InertControls, WindowControls, drag_on_pointer_down};
