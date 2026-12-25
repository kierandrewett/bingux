//! How wide each control is, from the text it holds (`implicitWidth` in the QML).
//!
//! The bar decides what overflows before it draws, as the QML does from the controls' implicit widths, so the same text engine
//! measures here that draws there.

use bingux_ui::controls::text_width;
use bingux_ui::desktop::activity_indicator_width;
use bingux_ui::style::{DESK_TEXT_STRONG, TextSize};
use bingux_ui::typography::TextStyle;

use crate::layout::{EDGE_WIDTH, Widths};
use crate::model::{Capture, Indicators, Keyboard, Privacy, TrayItem};
use bingux_shell_panes::monitor::Monitor;
use bingux_shell_panes::readout;

/// The side padding of the clock, the metrics and the controls pill: `Theme.barPrimaryPadding`.
pub const PRIMARY_PAD: f32 = 16.0;
/// The gap between a pill's children: `Theme.gap`.
pub const ITEM_GAP: f32 = 8.0;
/// The width of a tray item: `Theme.barIconTarget`.
pub const TRAY_ITEM: f32 = 32.0;
/// How many tray icons show before the row scrolls.
pub const TRAY_VISIBLE: usize = 12;
/// A status indicator's slot and the gap after it.
pub const SLOT: f32 = 28.0;

/// The 14 px semibold text of the clock and the keyboard label.
pub fn bar_style() -> TextStyle {
    TextStyle {
        tabular: true,
        ..DESK_TEXT_STRONG
    }
}

/// The 12 px semibold text of a readout.
pub fn small_style() -> TextStyle {
    TextStyle {
        size: TextSize::Dense,
        tabular: true,
        ..DESK_TEXT_STRONG
    }
}

/// The clock pill: the date, 8 px, the time, and 16 px at each end.
pub fn clock(date: &str, time: &str) -> f32 {
    text_width(date, bar_style()) + ITEM_GAP + text_width(time, bar_style()) + 2.0 * PRIMARY_PAD
}

/// One readout: caption, 4, the reserved value, 6 and the 42 px graph.
pub fn readout(monitor: Monitor) -> f32 {
    let style = small_style();
    let caption = text_width(readout::caption(monitor), style);
    let value = text_width(readout::reserved(monitor), style);
    (caption + 4.0 + value + 6.0 + 42.0).ceil()
}

/// The metrics pill: its readouts two to a column, 14 px between columns, and 16 px at each end.
pub fn metrics(monitors: &[Monitor]) -> f32 {
    let columns: Vec<f32> = monitors
        .chunks(2)
        .map(|pair| pair.iter().map(|m| readout(*m)).fold(0.0, f32::max))
        .collect();
    columns.iter().sum::<f32>() + columns.len().saturating_sub(1) as f32 * 14.0 + 2.0 * PRIMARY_PAD
}

/// The widest label of the keyboard selector: the widest short name, at least that of `--`.
pub fn keyboard_label(keyboard: &Keyboard) -> f32 {
    keyboard
        .sources
        .iter()
        .map(|source| {
            let name = if source.short_name.is_empty() {
                &source.id
            } else {
                &source.short_name
            };
            text_width(name, bar_style()).ceil()
        })
        .fold(text_width("--", bar_style()).ceil(), f32::max)
}

/// The keyboard selector: at least 32 px.
pub fn keyboard(keyboard: &Keyboard) -> f32 {
    (keyboard_label(keyboard) + 2.0 * PRIMARY_PAD).max(32.0)
}

/// The controls pill with every slot open: 28 px for each shown indicator less the last gap, and 16 px at each end.
pub fn controls(indicators: &Indicators) -> f32 {
    let shown = [
        indicators.link.shown(),
        indicators.sound.shown(),
        indicators.battery.present,
        indicators.bluetooth.is_some(),
        indicators.microphone.active,
        indicators.vpn.active,
        indicators.dnd.active,
        indicators.night_light.active,
        indicators.power.active,
        indicators.awake.active,
    ]
    .into_iter()
    .filter(|shown| *shown)
    .count();
    (shown as f32 * SLOT - 4.0).max(0.0) + 2.0 * PRIMARY_PAD
}

/// The bell: a 16 px icon and 16 px at each end, or the badge (at least 20 px) in its place.
pub fn bell(count: i64) -> f32 {
    if count > 0 {
        let label = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        let badge = (text_width(
            &label,
            TextStyle {
                size: TextSize::Dense,
                ..DESK_TEXT_STRONG
            },
        ) + 8.0)
            .max(20.0);
        badge + 2.0 * PRIMARY_PAD
    } else {
        EDGE_WIDTH as f32
    }
}

/// The tray: 32 px an item, 12 at most.
pub fn tray(items: &[TrayItem]) -> f32 {
    items.len().min(TRAY_VISIBLE) as f32 * TRAY_ITEM
}

/// The privacy indicators in a row 2 px apart.
pub fn privacy(privacy: &Privacy) -> f32 {
    let marks = usize::from(privacy.camera) + usize::from(privacy.microphone);
    marks as f32 * activity_indicator_width("", 1) + marks.saturating_sub(1) as f32 * 2.0
}

/// The recording indicator.
pub fn capture(capture: &Capture, label: &str) -> f32 {
    let icons = 1 + usize::from(capture.state == "countdown");
    activity_indicator_width(label, icons)
}

/// All of the right zone's present controls.
#[allow(clippy::too_many_arguments)]
pub fn right(
    indicators: &Indicators,
    keyboard_state: &Keyboard,
    tray_items: &[TrayItem],
    privacy_state: &Privacy,
    capture_state: &Capture,
    capture_label: &str,
    count: i64,
    metrics_monitors: Option<&[Monitor]>,
) -> Widths {
    Widths {
        capture: capture_state
            .busy()
            .then(|| f64::from(capture(capture_state, capture_label))),
        tray: (!tray_items.is_empty()).then(|| f64::from(tray(tray_items))),
        privacy: (privacy_state.camera || privacy_state.microphone)
            .then(|| f64::from(privacy(privacy_state))),
        metrics: metrics_monitors.map(|monitors| f64::from(metrics(monitors))),
        keyboard: keyboard_state
            .available
            .then(|| f64::from(keyboard(keyboard_state))),
        workspaces: None,
        controls: f64::from(controls(indicators)),
        notifications: f64::from(bell(count)),
    }
}
