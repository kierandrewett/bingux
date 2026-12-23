//! What the plugin says to the capture worker and what it hears (`design/surfaces/capture.md`, "The worker"): the worker is the
//! program `bingux-shell-client`, which the plugin starts for each job; [`Worker`] is the plugin's side of that, so the tool's
//! behaviour is tested against one that answers from a script.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::region::Region;
use crate::tool::Screen;

/// What the session can capture (the QML worker's `ready` event).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Screenshots and recordings of an output can be made.
    pub ready: bool,
    /// A window can be captured, and chosen on the selector.
    pub window: bool,
    /// Sound can be recorded.
    pub audio: bool,
    /// The end of a recording that the stop itself made can be cut (`cleanStop`).
    pub clean_stop: bool,
    /// Why not, when `ready` is false.
    pub reason: String,
}

/// The frozen pictures of the outputs (the QML worker's `preview` event).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frozen {
    /// The token the files were made under; empty when they could not be.
    pub token: String,
    /// The picture of each output by its name, without and with the pointer.
    pub images: BTreeMap<String, (PathBuf, PathBuf)>,
    /// Why there are none.
    pub warning: String,
}

impl Frozen {
    /// The files, for removing them.
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.images
            .values()
            .flat_map(|(plain, cursor)| [plain, cursor])
    }
}

/// What a capture says while it runs (the QML worker's events).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The wait before the capture, in seconds.
    Countdown(u32),
    /// The capture is being set up.
    Starting,
    /// A recording runs: when it started (seconds since the epoch), what of, and where it is on the layout for a region.
    Recording {
        started: f64,
        target: String,
        region: Option<Region>,
    },
    /// The recording is being written out.
    Finalizing,
    /// It was saved.
    Saved {
        path: String,
        copied: bool,
        kind: String,
        notified: bool,
    },
    /// It failed. A recording that was kept in part says where.
    Error { message: String, partial: String },
    /// It was cancelled.
    Cancelled,
}

impl Event {
    /// Whether nothing follows it.
    pub fn is_last(&self) -> bool {
        matches!(
            self,
            Self::Saved { .. } | Self::Error { .. } | Self::Cancelled
        )
    }

    /// Reads one line of the worker's output.
    pub fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.trim()).ok()?;
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        let flag = |key: &str| value[key].as_bool().unwrap_or(false);
        Some(match value["event"].as_str()? {
            "countdown" => {
                Self::Countdown(u32::try_from(value["seconds"].as_u64().unwrap_or(0)).unwrap_or(0))
            }
            "starting" => Self::Starting,
            "recording" => Self::Recording {
                started: value["started"].as_f64().unwrap_or(0.0),
                target: text("target"),
                region: value["region"].as_object().and_then(|region| {
                    let number = |key: &str| region.get(key).and_then(Value::as_f64);
                    Some(Region::new(
                        number("x")?,
                        number("y")?,
                        number("width")?,
                        number("height")?,
                    ))
                }),
            },
            "finalizing" => Self::Finalizing,
            "saved" => Self::Saved {
                path: text("path"),
                copied: flag("copied"),
                kind: text("kind"),
                notified: flag("notified"),
            },
            "error" => Self::Error {
                message: text("message"),
                partial: text("partial"),
            },
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
}

/// Reads the answer of `capabilities`.
pub fn parse_found(text: &str) -> Found {
    let Some(value) = text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    else {
        return Found {
            reason: "The capture worker did not answer".to_owned(),
            ..Found::default()
        };
    };
    let flag = |key: &str| value[key].as_bool().unwrap_or(false);
    Found {
        ready: flag("ready"),
        window: flag("window"),
        audio: flag("audio"),
        clean_stop: flag("cleanStop"),
        reason: value["reason"].as_str().unwrap_or_default().to_owned(),
    }
}

/// Reads the answer of `preview`.
pub fn parse_frozen(text: &str) -> Frozen {
    let Some(value) = text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    else {
        return Frozen {
            warning: "The capture worker did not answer".to_owned(),
            ..Frozen::default()
        };
    };
    let mut images = BTreeMap::new();
    if let Some(object) = value["images"].as_object() {
        for (name, files) in object {
            if let (Some(plain), Some(cursor)) = (files["plain"].as_str(), files["cursor"].as_str())
            {
                images.insert(name.clone(), (PathBuf::from(plain), PathBuf::from(cursor)));
            }
        }
    }
    Frozen {
        token: value["token"].as_str().unwrap_or_default().to_owned(),
        images,
        warning: value["warning"].as_str().unwrap_or_default().to_owned(),
    }
}

/// A job that is running: a countdown, a screenshot or a recording.
pub trait Job {
    /// Stops it: a recording is finished and saved, anything else is cancelled. `hovered_at` is the time, in milliseconds since
    /// the epoch, the pointer came onto the control that stopped it, so the end of a recording that is only the stop can be cut.
    fn stop(&self, hovered_at: Option<f64>);
}

/// The worker, as the tool uses it. Every answer comes back on the plugin's thread.
pub trait Worker {
    /// Asks what can be captured.
    fn capabilities(&self, done: Box<dyn FnOnce(Found)>);
    /// Takes the frozen pictures of `screens`.
    fn preview(&self, screens: &[Screen], done: Box<dyn FnOnce(Frozen)>);
    /// Starts a capture, given as the worker's request (JSON). `heard` is called with each event, and with the last one when the
    /// worker ends. `None` when the worker could not be started.
    fn start(&self, request: &str, heard: Box<dyn Fn(Event)>) -> Result<Box<dyn Job>, String>;
    /// Asks the desktop's file chooser for a folder: the path, or `None` when the user cancelled.
    fn choose_folder(&self, done: Box<dyn FnOnce(Result<Option<String>, String>)>);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_events_of_a_recording_are_read() {
        assert_eq!(
            Event::parse(r#"{"event":"countdown","seconds":3}"#),
            Some(Event::Countdown(3))
        );
        assert_eq!(
            Event::parse(r#"{"event":"starting","target":"region"}"#),
            Some(Event::Starting)
        );
        let recording = Event::parse(
            r#"{"event":"recording","path":"/x.mp4","started":1.5,"target":"region","region":{"x":1,"y":2,"width":30,"height":40}}"#,
        );
        assert_eq!(
            recording,
            Some(Event::Recording {
                started: 1.5,
                target: "region".to_owned(),
                region: Some(Region::new(1.0, 2.0, 30.0, 40.0)),
            })
        );
        assert_eq!(
            Event::parse(r#"{"event":"finalizing"}"#),
            Some(Event::Finalizing)
        );
    }

    #[test]
    fn a_saved_capture_and_an_error_end_the_events() {
        let saved = Event::parse(r#"{"event":"saved","path":"/a.png","copied":true,"kind":"screenshot","notified":false}"#).unwrap();
        assert!(saved.is_last());
        assert_eq!(
            saved,
            Event::Saved {
                path: "/a.png".to_owned(),
                copied: true,
                kind: "screenshot".to_owned(),
                notified: false
            }
        );
        let error = Event::parse(r#"{"event":"error","message":"no","partial":"/p.mp4"}"#).unwrap();
        assert!(error.is_last());
        assert!(Event::Cancelled.is_last());
        assert!(!Event::Starting.is_last());
        assert_eq!(Event::parse("not json"), None);
        assert_eq!(Event::parse(r#"{"event":"surprise"}"#), None);
    }

    #[test]
    fn what_the_session_can_capture_is_read_from_the_last_line() {
        let found = parse_found(
            "noise\n{\"ready\":true,\"window\":true,\"audio\":false,\"cleanStop\":true}\n",
        );
        assert_eq!(
            found,
            Found {
                ready: true,
                window: true,
                audio: false,
                clean_stop: true,
                reason: String::new()
            }
        );
        assert!(
            !parse_found(r#"{"ready":true}"#).clean_stop,
            "a worker that does not say can not cut"
        );
        let no = parse_found(r#"{"ready":false,"reason":"The compositor does not offer wl_shm"}"#);
        assert!(!no.ready && no.reason.contains("wl_shm"));
        assert!(!parse_found("").ready);
    }

    #[test]
    fn the_frozen_pictures_are_read_by_output_and_a_warning_leaves_none() {
        let frozen = parse_frozen(
            r#"{"event":"preview","token":"t1","images":{"DP-1":{"plain":"/r/t1-0-plain.png","cursor":"/r/t1-0-cursor.png"}}}"#,
        );
        assert_eq!(frozen.token, "t1");
        assert_eq!(frozen.files().count(), 2);
        assert_eq!(frozen.images["DP-1"].0, PathBuf::from("/r/t1-0-plain.png"));
        let none = parse_frozen(r#"{"event":"preview","token":"","images":{},"warning":"cannot"}"#);
        assert!(none.token.is_empty() && none.images.is_empty());
        assert_eq!(none.warning, "cannot");
    }
}
