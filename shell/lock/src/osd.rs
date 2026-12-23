//! The volume card on the lock screen (`SessionOsd.qml`, `OsdState.qml`).
//!
//! Gnoblin's key bindings do not run while the session is locked, so the lock handles the volume and microphone keys itself:
//! a key changes the default device through `wpctl`. The card does not come from the key. It comes from the same record the
//! desktop's OSD is drawn from, which `bingux-statusd` publishes as JSON lines on `$XDG_RUNTIME_DIR/bingux/osd-v2.sock`
//! (`docs/desktop-shell.md`, "OSD socket protocol v2"), so a change made by any other means shows the card too, and a key that
//! changes nothing (volume up at 100 percent) shows none.
//!
//! This module reads and checks the records, keeps one per monitor for 1.5 seconds, and names the card for an output.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bingux_ui::desktop::OsdReading;
use bingux_ui::session_lock::Poster;
use serde_json::Value;

use crate::app::Msg;

/// How long a record is shown (`OsdState.qml:15`).
pub const LIFETIME: Duration = Duration::from_millis(1500);

/// The most one record may be: the daemon sends at most this, and a longer line is a broken or hostile peer.
const MOST_RECORD_BYTES: u64 = 64 * 1024;

/// The volume step of a key press (the same as the Gnoblin key binding): 5 percent.
const STEP: f64 = 0.05;

/// One request for the card, checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The monitor the request is for; a newer record of the same monitor replaces the older.
    pub monitor: i64,
    /// The connectors of the monitor's outputs.
    pub outputs: Vec<String>,
    /// What the card shows.
    pub reading: OsdReading,
}

fn clean(text: &str, most: usize) -> bool {
    text.len() <= most && !text.chars().any(char::is_control)
}

/// Checks one JSON line against the protocol (version 2, limits as the QML enforces them) and reads the record from it.
pub fn parse(line: &str) -> Option<Record> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("protocolVersion")?.as_i64()? != 2 || value.get("type")?.as_str()? != "osd" {
        return None;
    }
    let names = value.get("outputNames")?.as_array()?;
    if names.is_empty() || names.len() > 16 {
        return None;
    }
    let mut outputs: Vec<String> = Vec::new();
    let mut total = 0;
    for name in names {
        let name = name.as_str()?;
        if name.is_empty() || !clean(name, 128) {
            return None;
        }
        total += name.len();
        if !outputs.iter().any(|seen| seen == name) {
            outputs.push(name.to_owned());
        }
    }
    if total > 1024 {
        return None;
    }
    let icon = value.get("icon")?.as_str()?;
    let label = value.get("label")?.as_str()?;
    if !clean(icon, 256) || !clean(label, 2048) {
        return None;
    }
    let level = value.get("level")?.as_f64()?;
    let maximum = value.get("maxLevel")?.as_f64()?;
    if !level.is_finite() || !maximum.is_finite() || level < -1.0 || maximum < -1.0 {
        return None;
    }
    Some(Record {
        monitor: value.get("monitorIndex")?.as_i64()?,
        outputs,
        reading: OsdReading::new(icon, label, level, maximum),
    })
}

/// The requests that are showing.
#[derive(Debug, Default)]
pub struct Requests {
    shown: Vec<(Record, Instant)>,
}

impl Requests {
    /// Takes a record: it replaces the one of its monitor and lives [`LIFETIME`] from `now`.
    pub fn show(&mut self, record: Record, now: Instant) {
        self.shown.retain(|(old, _)| old.monitor != record.monitor);
        self.shown.push((record, now + LIFETIME));
    }

    /// Drops what has run out.
    pub fn expire(&mut self, now: Instant) {
        self.shown.retain(|(_, until)| *until > now);
    }

    /// Every request that shows, with the connectors it is for.
    pub fn cards(&self) -> Vec<(Vec<String>, OsdReading)> {
        self.shown
            .iter()
            .map(|(record, _)| (record.outputs.clone(), record.reading.clone()))
            .collect()
    }

    /// What the card of `output` shows: the first request that names it.
    pub fn for_output(&self, output: &str) -> Option<&OsdReading> {
        self.shown
            .iter()
            .find(|(record, _)| record.outputs.iter().any(|name| name == output))
            .map(|(record, _)| &record.reading)
    }
}

/// The path of the daemon's socket.
fn socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("bingux/osd-v2.sock"))
}

/// Reads the daemon's records on a thread of its own and posts each. It connects again after a loss, 250 ms later and then
/// slower, up to 5 s (`OsdState.qml`). A line that is too long ends the connection.
pub fn listen(poster: Poster<Msg>) {
    let Some(path) = socket_path() else {
        return;
    };
    std::thread::spawn(move || {
        let mut wait = Duration::from_millis(250);
        loop {
            if let Ok(stream) = UnixStream::connect(&path) {
                wait = Duration::from_millis(250);
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    match (&mut reader)
                        .take(MOST_RECORD_BYTES + 1)
                        .read_line(&mut line)
                    {
                        Ok(0) | Err(_) => break,
                        Ok(read) if read as u64 > MOST_RECORD_BYTES => break,
                        Ok(_) => {
                            if let Some(record) = parse(line.trim_end()) {
                                if !poster.post(Msg::Osd(record)) {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(5));
        }
    });
}

/// What a volume or microphone key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Raise the default output by a step.
    VolumeUp,
    /// Lower it by a step.
    VolumeDown,
    /// Mute or unmute the default output.
    ToggleMute,
    /// Mute or unmute the default input.
    ToggleMicrophone,
}

impl Action {
    /// The action of a keysym name, if it is one of the four keys the lock handles (`SessionOsd.qml:49-65`).
    pub fn of(keysym: &str) -> Option<Self> {
        match keysym {
            "XF86AudioRaiseVolume" => Some(Self::VolumeUp),
            "XF86AudioLowerVolume" => Some(Self::VolumeDown),
            "XF86AudioMute" => Some(Self::ToggleMute),
            "XF86AudioMicMute" => Some(Self::ToggleMicrophone),
            _ => None,
        }
    }

    /// The `wpctl` calls that do it. A raise stops at 100 percent and unmutes, as the lock's slider does.
    pub fn commands(self) -> Vec<Vec<String>> {
        let sink = "@DEFAULT_AUDIO_SINK@";
        let step = format!("{}%", (STEP * 100.0) as u32);
        match self {
            Self::VolumeUp => vec![
                vec!["set-mute".into(), sink.into(), "0".into()],
                vec![
                    "set-volume".into(),
                    "-l".into(),
                    "1.0".into(),
                    sink.into(),
                    format!("{step}+"),
                ],
            ],
            Self::VolumeDown => vec![
                vec!["set-mute".into(), sink.into(), "0".into()],
                vec!["set-volume".into(), sink.into(), format!("{step}-")],
            ],
            Self::ToggleMute => vec![vec!["set-mute".into(), sink.into(), "toggle".into()]],
            Self::ToggleMicrophone => vec![vec![
                "set-mute".into(),
                "@DEFAULT_AUDIO_SOURCE@".into(),
                "toggle".into(),
            ]],
        }
    }
}

/// Runs the key's `wpctl` calls on a thread, so a slow audio server never stalls the lock's loop. Nothing is logged: the
/// calls carry no secret and their failure only means the volume did not change.
pub fn run(action: Action) {
    std::thread::spawn(move || {
        for arguments in action.commands() {
            let _ = Command::new("wpctl")
                .args(&arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"protocolVersion":2,"type":"osd","monitorIndex":0,"outputNames":["DP-1"],"icon":"audio-volume-high-symbolic","label":"Speakers","level":0.75,"maxLevel":1}"#;

    #[test]
    fn a_good_record_is_read() {
        let record = parse(GOOD).expect("a record");
        assert_eq!(record.monitor, 0);
        assert_eq!(record.outputs, ["DP-1"]);
        assert_eq!(record.reading.percent(), 75);
    }

    #[test]
    fn records_that_break_the_protocol_are_refused() {
        for bad in [
            GOOD.replace("\"protocolVersion\":2", "\"protocolVersion\":1"),
            GOOD.replace("\"type\":\"osd\"", "\"type\":\"other\""),
            GOOD.replace("[\"DP-1\"]", "[]"),
            GOOD.replace("[\"DP-1\"]", "[\"\"]"),
            GOOD.replace("DP-1", "DP\\u00001"),
            GOOD.replace("\"level\":0.75", "\"level\":-2"),
            GOOD.replace("Speakers", "Speak\\ners"),
            "not json".to_owned(),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
        let many: Vec<String> = (0..17).map(|n| format!("\"O-{n}\"")).collect();
        assert_eq!(
            parse(&GOOD.replace("[\"DP-1\"]", &format!("[{}]", many.join(",")))),
            None
        );
    }

    #[test]
    fn a_status_record_has_no_level() {
        let record = parse(&GOOD.replace(
            "\"level\":0.75,\"maxLevel\":1",
            "\"level\":-1,\"maxLevel\":-1",
        ))
        .expect("a record");
        assert!(!record.reading.has_level());
    }

    #[test]
    fn a_request_shows_for_one_and_a_half_seconds_on_the_outputs_it_names() {
        let mut requests = Requests::default();
        let start = Instant::now();
        requests.show(parse(GOOD).expect("a record"), start);
        assert!(requests.for_output("DP-1").is_some());
        assert!(requests.for_output("HDMI-A-1").is_none());
        requests.expire(start + Duration::from_millis(1499));
        assert!(requests.for_output("DP-1").is_some());
        requests.expire(start + LIFETIME);
        assert!(requests.for_output("DP-1").is_none());
    }

    #[test]
    fn a_newer_record_of_a_monitor_replaces_the_older() {
        let mut requests = Requests::default();
        let start = Instant::now();
        requests.show(parse(GOOD).expect("a record"), start);
        requests.show(
            parse(&GOOD.replace("0.75", "0.5")).expect("a record"),
            start + Duration::from_millis(700),
        );
        assert_eq!(
            requests.for_output("DP-1").map(OsdReading::percent),
            Some(50)
        );
        requests.expire(start + Duration::from_millis(1600));
        assert!(
            requests.for_output("DP-1").is_some(),
            "the newer record has its own 1.5 seconds"
        );
    }

    #[test]
    fn the_four_keys_and_nothing_else_are_the_lock_s() {
        assert_eq!(Action::of("XF86AudioRaiseVolume"), Some(Action::VolumeUp));
        assert_eq!(
            Action::of("XF86AudioMicMute"),
            Some(Action::ToggleMicrophone)
        );
        assert_eq!(Action::of("a"), None);
        let up = Action::VolumeUp.commands();
        assert_eq!(
            up[1],
            ["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"],
            "a raise stops at 100 percent"
        );
    }
}
