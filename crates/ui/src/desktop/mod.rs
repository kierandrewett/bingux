//! The desktop components: what the Bingux shell (the top bar, popups, the dock,
//! notifications, the OSD, search and the lock screen) is built from, as general controls an
//! app can use too.
//!
//! The shell's look is glass: translucent cards over a blurred wallpaper, a 32 px bar and
//! compact 12 and 14 px type. The tokens are in [`crate::style`] ([`DeskPaint`], the `Box*`
//! and `Desk*` sizes, [`DeskMotion`]); the components here put them together, and each cites
//! the QML it ports in `shell/bingux` with the numbers it matches. `docs/bingux-ui.md`,
//! "Desktop components", lists them all.
//!
//! - **Density:** every component is laid out at the regular size class. Wrap a desktop tree
//!   in [`desktop_scope`], which pins it, so a touch on the screen never makes the bar grow.
//! - **Palette:** one set of dark surfaces in every GNOME colour scheme, as `Theme.qml` has it;
//!   the scheme only changes the accent ([`Tokens::desktop`]). [`desktop_scope`] provides it, and an
//!   app keeps its own scheme outside the scope.
//! - **Glass:** a surface that lets the wallpaper through draws a translucent fill. A host
//!   that can blur what is behind it (a Gnoblin node with a backdrop effect) does so under
//!   the card; a host that cannot gets the flat palette ([`Tokens::flat_desktop`]), as the QML
//!   does in software mode. Corners, outlines and shadows of a popup card are [`PopupChrome`]
//!   data the host can draw as node effects, or [`popup_card`] draws in the tree.
//! - **Menus:** one component, [`desk_menu`], draws every menu of the shell on the popup card
//!   (see the module's page in `design/surfaces/menu.md`).
//! - **Motion:** what a host runs on a whole surface (a popup opening, a tooltip fading) is sampled
//!   from [`DeskMotion`] and [`Curve`]; motion inside a component (hover, a switch's thumb, a
//!   rolling number) is repainted by the component along the same tokens.
//!
//! [`Tokens::flat_desktop`]: crate::theme::Tokens::flat_desktop
//! [`Tokens::desktop`]: crate::theme::Tokens::desktop

mod accent;
mod bar;
mod capped_scroll;
mod capture;
mod cards;
mod control;
mod count;
mod dialog;
mod dock;
mod emoji;
mod folder;
mod graph;
mod greeter;
mod icon_burst;
mod kiosk;
mod kiosk_form;
mod label;
mod marquee;
mod media_card;
pub(crate) mod menu;
mod notification;
mod notification_history;
mod notification_list;
mod osd;
mod popup;
mod readouts;
mod rich_text;
mod row;
mod scope;
mod search_input;
mod search_preview;
mod search_row;
mod session;
mod slider;
mod spinner;
mod state_message;
mod status;
mod switcher;
mod symbolic;
mod symbolic_set;
mod table;
mod table_parts;
mod tabs;
mod tooltip;
mod workspace_change;

#[cfg(all(test, feature = "testing"))]
mod capture_motion_tests;
#[cfg(all(test, feature = "testing"))]
mod tests;

pub use crate::style::desktop::ICON_SHADOW;
pub use accent::{IconAccent, icon_accent, icon_accent_read, prefetch_icon_accent};
pub use bar::{
    BarControlSurface, BarState, DeskIconButton, Pill, TRAY_WHEEL, bar_control_surface,
    desk_icon_button, pill,
};
pub use capped_scroll::{CappedScroll, capped_scroll};
pub use capture::{
    CAPTURE_COMPACT_HEIGHT, CAPTURE_COMPACT_WIDTH, CAPTURE_EXPANDED_WIDTH, CAPTURE_HANDLE_HIT,
    CaptureCloseButton, CaptureDrag, CaptureGuide, CaptureGuideView, CaptureKind,
    CaptureOptionsView, CaptureOverlay, CaptureOverlayView, CapturePages, CaptureRect,
    CaptureTarget, CaptureTip, CaptureToolbar, CaptureToolbarActions, CaptureToolbarView,
    CaptureWindowView, capture_close_button, capture_guide, capture_overlay,
    capture_settings_height, capture_toolbar,
};
pub use cards::{
    MEDIA_HEIGHT, MENU_CARD_WIDTH, MediaAction, MediaCard, MediaView, media_card, time_label,
};
pub use control::{
    ButtonTone, ControlState, DeskButton, control_surface, control_switch, desk_button,
    segment_rail, state_fill,
};
pub use count::{AnimatedCount, animated_count, rolling_text};
pub use dialog::{
    DIALOG_WIDTH, DeskDialog, DeskDialogRow, DeskDialogSwitchRow, desk_dialog, desk_dialog_row,
    desk_dialog_switch_row,
};
pub use dock::{
    AppBody, Badges, Body, DockChrome, DockStrip, Dot, FolderBody, Indicators, LoadingPill, Mini,
    Plate, Tile, dock_strip, filled_dock_strip,
};
pub use emoji::{
    EMOJI_CARD_HEIGHT, EMOJI_CARD_WIDTH, EMOJI_CATEGORIES, EMOJI_CELL_HEIGHT, EMOJI_COLUMNS,
    EMOJI_CONTENT_HEIGHT, EMOJI_CONTENT_WIDTH, EmojiActions, EmojiCategory, EmojiCell, EmojiFocus,
    EmojiPicker, EmojiView, SKIN_TONE_IDS, SKIN_TONES, emoji_picker,
};
pub use folder::{
    COLUMNS as FOLDER_COLUMNS, CardCell, CardGeometry, CardIcon, CardPage, CardRect, CellPlate,
    FolderCardView, FolderChrome, OptionsTarget, PAGE_SIZE as FOLDER_PAGE_SIZE,
    RADIUS as FOLDER_RADIUS, Rename, folder_card,
};
pub use graph::{
    GraphSeries, MetricGraph, graph_nearest, graph_peak, graph_segments, graph_window,
    metric_graph, rate_maximum,
};
pub use greeter::{
    AccountRow, AccountSheet, CornerLead, GreeterEvent, GreeterScreen, GreeterView, NetworkState,
    PowerAction, PowerEvent, PowerPanel, PowerView, ProgressAction, ProgressView, SHEET_CLOSE_DRAG,
    SWIPE_OPEN, SessionButton, SessionGesture, SessionNetworkPill, SessionProgress, SheetEvent,
    SheetView, account_sheet, greeter_screen, power_panel, pulse_level, session_button,
    session_gesture, session_network_pill, session_progress,
};
pub use icon_burst::{BURST_SCALE, IconBurst, burst_edge, icon_burst};
pub use kiosk::{
    CARD_RADIUS, KioskCard, KioskChrome, KioskEvent, KioskMetrics, KioskPageStack, KioskScreen,
    PAGE_SLIDE, kiosk_backdrop, kiosk_card, kiosk_page_stack, kiosk_screen, kiosk_sweep,
};
pub use kiosk_form::{
    KioskField, KioskLog, KioskNotice, KioskOption, KioskPill, KioskScroll, KioskSwitchRow,
    KioskText, KioskTone, kiosk_badge, kiosk_chip, kiosk_field, kiosk_gutter, kiosk_log,
    kiosk_notice, kiosk_option, kiosk_scroll, kiosk_switch_row, kiosk_text,
};
pub use label::{DisplayLabel, LABEL_MARGIN, display_label};
pub use marquee::{MarqueeRun, MarqueeText, marquee_text, run_width};
pub use media_card::{CompactMediaAction, CompactMediaCard, CompactMediaState, compact_media_card};
pub use menu::{
    DeskMenu, DeskMenuAt, DeskMenuCard, DeskMenuItem, DeskRowButton, MenuLayout, MenuMotion,
    RevealOrigin, RowGlyph, SAFE_AREA, desk_menu, desk_menu_card, desk_menu_content,
    desk_menu_item, desk_menu_section, desk_menu_separator, desk_row_button, desk_submenu,
};
pub use notification::{
    CARD_WIDTH, CardAction, CardData, CardFill, DISMISS_DISTANCE, GroupToggle, NotificationCard,
    Swipe, menu_card_height, notification_card,
};
pub use notification_history::{HistoryGroup, NotificationHistory, notification_history};
pub use notification_list::{
    NOTIFICATION_LIST_MAX, NOTIFICATION_WHEEL, NotificationList, notification_list,
    notification_list_height,
};
pub use osd::{OsdCard, OsdIdle, OsdReading, osd_card, osd_idle};
pub use popup::{ChromeDraw, PopupCard, PopupChrome, Reveal, popup_card};
pub use readouts::{MetricReadout, MetricScale, metric_readout_width, metric_readouts};
pub use row::{ControlRow, ListSection, RowShape, control_row, list_section};
pub use scope::{DesktopScope, FlatDesktopScope, Stage, desktop_scope, flat_desktop_scope, stage};
pub use search_input::{
    FieldAction, FieldReading, INPUT_TEXT, SearchInput, TEXT_LEFT, input_height, search_input,
};
pub use search_preview::{
    DbView, PaneAction, PaneBody, PaneFact, PanePage, PaneView, PreviewPane, search_preview,
};
pub use search_row::{
    CARD_INSET, EDGE_INSET, PREVIEW_RESERVE, RowIcon, RowKind, RowPreview, SearchRow, search_row,
};
pub use session::{
    AVATAR_SIZE, BarView, CLOCK_TIME, CardView, ClockFace, FIELD_HEIGHT, FIELD_WIDTH,
    FieldBackdrop, FieldText, FieldView, LayoutChoice, LayoutView, SESSION_CARD_WIDTH, ScreenView,
    SessionAvatar, SessionBackground, SessionBar, SessionCard, SessionClock, SessionField,
    SessionLayoutPill, SessionLink, SessionLookScope, SessionOsd, SessionScreen, SessionScrim,
    SessionSpinner, initials, monogram_colours, monogram_hue, pulse_opacity, session_avatar,
    session_background, session_bar, session_card, session_clock, session_field,
    session_layout_pill, session_link, session_look, session_osd, session_screen, session_scrim,
    session_spinner, shake_offset,
};
pub use slider::{
    MEDIA_SEEK_SECONDS, MEDIA_SEEK_WHEEL, SeekSlider, SessionSlider, VOLUME_WHEEL,
    VOLUME_WHEEL_SIZE, seek_slider, session_slider,
};
pub use spinner::{DeskSpinner, desk_spinner};
pub use state_message::{STATE_MESSAGE_INSET, StateMessage, StateTone, state_message};
pub use status::{
    ActivityIndicator, NotificationBadge, StatusIndicator, activity_indicator,
    activity_indicator_width, notification_badge, status_indicator,
};
pub use switcher::{
    CARD_MIN_WIDTH, CARD_PADDING, CardBox, GRID_GAP, HEADER_HEIGHT, SwitcherCard, SwitcherLayout,
    SwitcherRect, WindowSwitcher, grid_max_width, switcher_layout, window_switcher,
};
pub use symbolic::{SymbolicIcon, symbolic_bytes, symbolic_icon, symbolic_names};
pub use table::{
    DeskColumn, DeskHeading, DeskTable, HEADING_HEIGHT, column_widths, desk_table, table_step,
    table_text, table_text_end,
};
pub use table_parts::{
    TableCell, TableColumn, TableHeader, TableRow, table_cell, table_header, table_row,
};
pub use tabs::{PageTabs, page_tabs};
pub use tooltip::{AnchorRect, TooltipBubble, TooltipDetail, tooltip_bubble};
pub use workspace_change::{CHANGE_MARGIN, WorkspaceChangeCard, workspace_change_card};

/// A desktop colour as a [`crate::style::Paint`], for the `bg(..)` and `ink(..)` utilities.
pub(crate) const fn paint(paint: crate::style::DeskPaint) -> crate::style::Paint {
    crate::style::Paint::Desk(paint)
}
