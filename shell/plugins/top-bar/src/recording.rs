//! The recording indicator's data: what the capture plugin says of the capture that runs (`RecordingIndicator.qml`).
//!
//! The capture plugin (`design/surfaces/capture.md`) emits [`STATE_EVENT`] with its status as JSON each time the capture's phase
//! changes: `state` (`countdown`, `starting`, `recording`, `finalizing`, and `saved`, `error` or `idle` for none), `countdown` (the
//! seconds it began with) and `started` (when the recording began, in seconds since the epoch). The bar keeps the seconds going
//! by itself, as the QML's one-second timer did: the countdown goes down, the elapsed time `m:ss` goes up. A press on the indicator
//! calls [`STOP_EXPORT`].

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use bingux_ui::embed::view::WritableUtils;
use gnoblin::services::Val;
use gnoblin::{Host, LogLevel};

use crate::model::{Capture, Hub};

/// The plugin event the capture plugin emits when the capture's phase changes.
pub const STATE_EVENT: &str = "bingux.capture.state";
/// The capture plugin's export that finishes a recording or cancels a capture that has not begun.
pub const STOP_EXPORT: &str = "capture::stop";

/// The seconds as the indicator writes them: `m:ss`.
pub fn elapsed_text(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// What the status of the capture plugin says, and when the recording began.
pub fn read(status: &str, now: f64) -> Option<(Capture, f64)> {
    let value: serde_json::Value = serde_json::from_str(status).ok()?;
    let state = match value["state"].as_str()? {
        phase @ ("countdown" | "starting" | "recording" | "finalizing") => phase,
        _ => "idle",
    };
    let started = value["started"].as_f64().unwrap_or(0.0);
    let elapsed = if state == "recording" && started > 0.0 {
        elapsed_text((now - started).max(0.0) as u64)
    } else {
        elapsed_text(0)
    };
    Some((
        Capture {
            state: state.to_owned(),
            countdown: u32::try_from(value["countdown"].as_u64().unwrap_or(0)).unwrap_or(0),
            elapsed,
            clean_stop: false,
        },
        started,
    ))
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

fn write(hub: &Hub, next: Capture) {
    let mut state = hub.model.capture;
    if *state.peek() != next {
        state.set(next);
        hub.wake();
    }
}

/// Follows the capture plugin: the indicator takes its phase from each event and counts the seconds between them.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn start(host: &Host, hub: &Hub) -> gnoblin::Result<()> {
    let began = Rc::new(Cell::new(0.0_f64));
    {
        let (hub, began) = (hub.clone(), Rc::clone(&began));
        host.on_event(STATE_EVENT, move |args| {
            if let Some(Val::Text(status)) = args.first()
                && let Some((capture, started)) = read(status, now_seconds())
            {
                began.set(started);
                write(&hub, capture);
            }
            Ok(())
        })?;
    }
    let hub = hub.clone();
    host.every(1000, move |_| {
        let mut next = hub.model.capture.peek().clone();
        match next.state.as_str() {
            "recording" => {
                next.elapsed = elapsed_text((now_seconds() - began.get()).max(0.0) as u64)
            }
            "countdown" => next.countdown = next.countdown.saturating_sub(1),
            _ => return,
        }
        write(&hub, next);
    })?;
    Ok(())
}

/// Asks the capture plugin to stop: `hovered_at` is when the pointer came onto the control, in milliseconds since the epoch.
pub fn stop(host: &Host, hovered_at: Option<i64>) {
    let at = hovered_at.map_or_else(String::new, |ms| ms.to_string());
    if let Err(error) = host.call_export(STOP_EXPORT, &[Val::Text(at)]) {
        host.log_at(
            LogLevel::Info,
            &format!("top-bar: the capture could not be stopped: {error}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_elapsed_time_is_minutes_and_two_digit_seconds() {
        assert_eq!(elapsed_text(0), "0:00");
        assert_eq!(elapsed_text(59), "0:59");
        assert_eq!(elapsed_text(61), "1:01");
        assert_eq!(elapsed_text(3600), "60:00");
    }

    #[test]
    fn a_recording_status_gives_the_phase_and_the_time_since_it_began() {
        let status = r#"{"state":"recording","countdown":0,"started":1000.0}"#;
        let (capture, started) = read(status, 1075.4).unwrap();
        assert_eq!(capture.state, "recording");
        assert_eq!(capture.elapsed, "1:15");
        assert_eq!(started, 1000.0);
        assert!(capture.recording() && capture.busy());
    }

    #[test]
    fn a_countdown_keeps_the_seconds_it_began_with() {
        let (capture, _) = read(r#"{"state":"countdown","countdown":5}"#, 10.0).unwrap();
        assert_eq!(
            (capture.state.as_str(), capture.countdown),
            ("countdown", 5)
        );
        assert_eq!(capture.elapsed, "0:00");
    }

    #[test]
    fn saved_error_and_idle_are_no_indicator() {
        for state in ["saved", "error", "idle", "selecting", "preparing"] {
            let (capture, _) = read(&format!(r#"{{"state":"{state}"}}"#), 0.0).unwrap();
            assert!(!capture.busy(), "{state}");
        }
        assert!(read("not json", 0.0).is_none());
    }
}
