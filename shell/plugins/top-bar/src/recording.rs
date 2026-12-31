//! The recording indicator's data: what the capture plugin says of the capture that runs (`RecordingIndicator.qml`).
//!
//! The capture plugin (`design/surfaces/capture.md`) emits [`STATE_EVENT`] with its status as JSON each time the capture's phase
//! changes: `state` (`countdown`, `starting`, `recording`, `finalizing`, and `saved`, `error` or `idle` for none), `countdown` (the
//! seconds it began with) and `started` (when the recording began, in seconds since the epoch). The bar keeps the seconds going
//! by itself, as the QML's one-second timer did: the countdown goes down, the elapsed time `m:ss` goes up. A press on the indicator
//! calls [`STOP_EXPORT`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use bingux_shell_host::Say;
use bingux_ui::embed::view::WritableUtils;
use gnoblin::services::Val;
use gnoblin::{Host, LogLevel, Subscription};

use crate::model::{Capture, Hub, StopHover};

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
            clean_stop: value["cleanStop"].as_bool().unwrap_or(false),
            hover: None,
        },
        started,
    ))
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

fn now_ms() -> i64 {
    (now_seconds() * 1000.0) as i64
}

fn set(hub: &Hub, next: Capture) {
    let mut state = hub.model.capture;
    if *state.peek() != next {
        state.set(next);
        hub.wake();
    }
}

/// What the capture plugin said, kept with the hover the pointer made on the indicator: a hover belongs to one recording, so it
/// goes when a recording starts or ends (`onIsRecordingChanged: hoveredAt = 0`).
fn with_hover(previous: &Capture, mut next: Capture) -> Capture {
    if previous.recording() == next.recording() {
        next.hover.clone_from(&previous.hover);
    }
    next
}

fn write(hub: &Hub, next: Capture) {
    let previous = hub.model.capture.peek().clone();
    set(hub, with_hover(&previous, next));
}

/// The hover the pointer makes on the indicator: on a recording that can be trimmed, the time it came is what a stop cuts the
/// recording at and the tooltip says so (`hoveredAt = hovered && capture.recording && capture.cleanStop ? Date.now() : 0`).
fn hovered(capture: &Capture, entered: bool, now_ms: i64) -> Option<StopHover> {
    (entered && capture.recording() && capture.clean_stop).then(|| StopHover {
        at_ms: now_ms,
        time: capture.elapsed.clone(),
    })
}

/// The pointer came onto the indicator or left it.
pub fn hover(hub: &Hub, entered: bool) {
    let mut next = hub.model.capture.peek().clone();
    next.hover = hovered(&next, entered, now_ms());
    set(hub, next);
}

/// Follows the capture plugin: the indicator takes its phase from each event and counts the seconds between them.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn start(host: &Host, hub: &Hub) -> gnoblin::Result<()> {
    let began = Rc::new(Cell::new(0.0_f64));
    // The one-second timer runs only while the indicator counts: a bar with no capture has no timer to wake the plugin thread
    // for nothing once a second.
    let ticking: Rc<RefCell<Option<Subscription>>> = Rc::default();
    let (state_hub, state_began, state_host) = (hub.clone(), Rc::clone(&began), host.clone());
    host.on_event(STATE_EVENT, move |args| {
        if let Some(Val::Text(status)) = args.first()
            && let Some((capture, started)) = read(status, now_seconds())
        {
            state_began.set(started);
            let counting = counts(&capture.state);
            write(&state_hub, capture);
            let mut timer = ticking.borrow_mut();
            if counting && timer.is_none() {
                let (hub, began) = (state_hub.clone(), Rc::clone(&state_began));
                // A state that counts nothing ends the timer in the event that brings it, below.
                *timer = state_host
                    .every(1000, move |_| {
                        tick(&hub, &began);
                    })
                    .ok();
            } else if !counting && let Some(timer) = timer.take() {
                let _ = timer.unsubscribe();
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Whether the indicator counts seconds in `state`.
fn counts(state: &str) -> bool {
    matches!(state, "recording" | "countdown")
}

/// One second of the indicator: the countdown goes down or the elapsed time goes up.
fn tick(hub: &Hub, began: &Cell<f64>) {
    let mut next = hub.model.capture.peek().clone();
    match next.state.as_str() {
        "recording" => next.elapsed = elapsed_text((now_seconds() - began.get()).max(0.0) as u64),
        "countdown" => next.countdown = next.countdown.saturating_sub(1),
        _ => return,
    }
    write(hub, next);
}

/// Asks the capture plugin to stop: `hovered_at` is when the pointer came onto the control, in milliseconds since the epoch.
pub fn stop(host: &Host, hovered_at: Option<i64>) {
    let at = hovered_at.map_or_else(String::new, |ms| ms.to_string());
    if let Err(error) = host.call_export(STOP_EXPORT, &[Val::Text(at)]) {
        host.say(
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

    fn recording(clean_stop: bool) -> Capture {
        read(
            &format!(r#"{{"state":"recording","started":1000.0,"cleanStop":{clean_stop}}}"#),
            1075.0,
        )
        .unwrap()
        .0
    }

    #[test]
    fn the_worker_telling_it_can_cut_makes_the_recording_trimmable() {
        assert!(recording(true).clean_stop);
        assert!(!recording(false).clean_stop);
        assert!(!read(r#"{"state":"recording"}"#, 0.0).unwrap().0.clean_stop);
    }

    #[test]
    fn a_hover_on_a_trimmable_recording_keeps_the_time_and_the_elapsed_text() {
        let capture = recording(true);
        assert_eq!(
            hovered(&capture, true, 1_075_000),
            Some(StopHover {
                at_ms: 1_075_000,
                time: "1:15".to_owned()
            })
        );
        assert_eq!(
            hovered(&capture, false, 1_075_000),
            None,
            "it ends with the hover"
        );
        assert_eq!(
            hovered(&recording(false), true, 1_075_000),
            None,
            "a worker that cannot cut leaves the stop plain"
        );
        let (countdown, _) = read(
            r#"{"state":"countdown","countdown":3,"cleanStop":true}"#,
            0.0,
        )
        .unwrap();
        assert_eq!(
            hovered(&countdown, true, 5),
            None,
            "only a recording is trimmed"
        );
    }

    #[test]
    fn the_hover_stays_through_the_seconds_of_a_recording_and_goes_when_it_ends() {
        let mut held = recording(true);
        held.hover = hovered(&held, true, 1_075_000);
        let later = read(
            r#"{"state":"recording","started":1000.0,"cleanStop":true}"#,
            1100.0,
        )
        .unwrap()
        .0;
        assert_eq!(with_hover(&held, later).hover, held.hover);
        let finalizing = read(r#"{"state":"finalizing","cleanStop":true}"#, 1100.0)
            .unwrap()
            .0;
        assert_eq!(with_hover(&held, finalizing).hover, None);
        let idle = Capture::default();
        let again = recording(true);
        assert_eq!(
            with_hover(&idle, again).hover,
            None,
            "a new recording starts without one"
        );
    }
}
