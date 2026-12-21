//! The keyboard layouts of the bar's selector (`InputSourceSelector.qml`, `Metrics.qml`).
//!
//! The compositor's input sources reach the bar through `bingux-statusd`, which publishes its records as JSON lines on
//! `$XDG_RUNTIME_DIR/bingux/metrics-v1.sock` (`services/statusd/README.md`). This module reads the stream on a thread of its
//! own, keeps only the layouts of each record, and drops them when no record has come for 5 seconds, as the QML does. A change
//! is made through `gnoblinctl input select TYPE ID`, which the compositor honours while the session is locked.

use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use bingux_ui::desktop::{LayoutChoice, LayoutView};
use bingux_ui::session_lock::Poster;
use serde_json::Value;

use crate::app::Msg;

/// The most a record may be: the QML refuses a larger one (`Metrics.qml`, 8 MiB).
const MOST_RECORD_BYTES: u64 = 8 * 1024 * 1024;
/// How long the layouts stay without a record: `Metrics.available` (5 s).
const STALE: Duration = Duration::from_secs(5);
/// Most layouts and the most bytes in one of their fields that a record may carry (`Metrics.qml:17-18`).
const MOST_SOURCES: usize = 32;
const MOST_FIELD: usize = 128;
/// The selector's label is cut to this many characters (`InputSourceSelector.qml:26-31`).
const LABEL_CHARS: usize = 12;

/// One layout of a record, with the two words the compositor knows it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// `xkb` or `ibus`.
    pub kind: String,
    /// The layout's id in that kind.
    pub id: String,
    short: String,
    name: String,
}

/// The layouts of one record and the one in use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layouts {
    pub sources: Vec<Source>,
    pub current: Option<usize>,
}

impl Layouts {
    /// What the bar shows of them while no change is under way and none has failed, or the layout Super+Space has reached.
    pub fn view(&self, busy: bool, error: Option<String>, cycling: Option<usize>) -> LayoutView {
        LayoutView {
            choices: self
                .sources
                .iter()
                .map(|source| LayoutChoice {
                    short: source.short.chars().take(LABEL_CHARS).collect(),
                    name: source.name.clone(),
                })
                .collect(),
            current: self.current,
            busy,
            error,
            cycling,
        }
    }
}

fn field(value: &Value, key: &str) -> Option<String> {
    let text = value.get(key)?.as_str()?;
    (text.len() <= MOST_FIELD).then(|| text.to_owned())
}

fn source(value: &Value) -> Option<Source> {
    let kind = field(value, "type")?;
    let id = field(value, "id")?;
    let short = field(value, "shortName")?;
    let name = field(value, "displayName")?;
    Some(Source {
        short: if short.is_empty() { id.clone() } else { short },
        kind,
        id,
        name,
    })
}

/// Reads the layouts out of one line of the stream. `Some(None)` is a record that says the desktop state is not available (the
/// selector is absent then), `None` a line that is not a metrics record or whose layouts are not valid.
pub fn parse(line: &str) -> Option<Option<Layouts>> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("protocolVersion")?.as_i64()? != 1 || value.get("type")?.as_str()? != "metrics" {
        return None;
    }
    // A record without the desktop state is an older daemon's: no layouts, and nothing wrong with the record.
    let Some(available) = value.get("desktopStateAvailable") else {
        return Some(None);
    };
    if !available.as_bool()? {
        return Some(None);
    }
    let listed = value.get("inputSources")?.as_array()?;
    if listed.len() > MOST_SOURCES {
        return None;
    }
    let sources = listed.iter().map(source).collect::<Option<Vec<_>>>()?;
    let current = match value.get("currentInputSource")? {
        Value::Null => None,
        one => {
            let current = source(one)?;
            sources
                .iter()
                .position(|each| each.kind == current.kind && each.id == current.id)
                // The QML falls back to the first row when the current layout is not among those on offer.
                .or(Some(0))
                .filter(|_| !sources.is_empty())
        }
    };
    Some(Some(Layouts { sources, current }))
}

fn socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("bingux/metrics-v1.sock"))
}

/// Reads the daemon's records on a thread of its own and posts the layouts of each. It posts `None` when 5 s pass without a
/// record or the connection is lost, and connects again after a loss, 250 ms later and then slower, up to 5 s.
pub fn listen(poster: Poster<Msg>) {
    let Some(path) = socket_path() else {
        return;
    };
    std::thread::spawn(move || {
        let mut wait = Duration::from_millis(250);
        loop {
            if let Ok(stream) = UnixStream::connect(&path) {
                wait = Duration::from_millis(250);
                let _ = stream.set_read_timeout(Some(STALE));
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    match (&mut reader)
                        .take(MOST_RECORD_BYTES + 1)
                        .read_line(&mut line)
                    {
                        Ok(0) => break,
                        Ok(read) if read as u64 > MOST_RECORD_BYTES => break,
                        Ok(_) => {
                            if let Some(layouts) = parse(line.trim_end())
                                && !poster.post(Msg::Layouts(layouts))
                            {
                                return;
                            }
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                ErrorKind::WouldBlock | ErrorKind::TimedOut
                            ) =>
                        {
                            // Nothing for 5 s: the daemon is stuck or gone, and the selector goes (`Metrics.available`).
                            if !poster.post(Msg::Layouts(None)) {
                                return;
                            }
                        }
                        Err(_) => break,
                    }
                }
                if !poster.post(Msg::Layouts(None)) {
                    return;
                }
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(5));
        }
    });
}

/// Changes the layout to `source` with `gnoblinctl input select` on a thread of its own, and posts whether it worked. Nothing
/// is logged: the call carries no secret, and its failure is shown in the menu.
pub fn select(source: &Source, poster: Poster<Msg>) {
    let (kind, id) = (source.kind.clone(), source.id.clone());
    std::thread::spawn(move || {
        let worked = Command::new("gnoblinctl")
            .args(["input", "select", &kind, &id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        poster.post(Msg::LayoutChanged(worked));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = r#"{"protocolVersion":1,"type":"metrics","cpuPercent":12.5,"memoryTotalBytes":16,"memoryUsedBytes":12,"networkReceiveBytesPerSecond":null,"networkTransmitBytesPerSecond":null,"desktopStateAvailable":true,"inputSources":[{"type":"xkb","id":"gb","shortName":"en","displayName":"English (UK)"},{"type":"xkb","id":"de","shortName":"","displayName":"German"}],"currentInputSource":{"type":"xkb","id":"de","shortName":"","displayName":"German"}}"#;

    #[test]
    fn a_record_gives_its_layouts_and_the_one_in_use() {
        let layouts = parse(RECORD).unwrap().unwrap();
        assert_eq!(layouts.sources.len(), 2);
        assert_eq!(layouts.current, Some(1));
        let view = layouts.view(false, None, None);
        // A layout with no short name is labelled with its id.
        assert_eq!(view.choices[1].short, "de");
        assert_eq!(view.choices[0].name, "English (UK)");
    }

    #[test]
    fn a_record_without_desktop_state_has_no_layouts() {
        let line = r#"{"protocolVersion":1,"type":"metrics","desktopStateAvailable":false,"inputSources":[],"currentInputSource":null}"#;
        assert_eq!(parse(line), Some(None));
        assert_eq!(
            parse(r#"{"protocolVersion":1,"type":"metrics"}"#),
            Some(None)
        );
    }

    #[test]
    fn a_current_layout_the_list_lacks_falls_back_to_the_first_row() {
        let line = RECORD.replace(
            r#""currentInputSource":{"type":"xkb","id":"de""#,
            r#""currentInputSource":{"type":"xkb","id":"fr""#,
        );
        assert_eq!(parse(&line).unwrap().unwrap().current, Some(0));
    }

    #[test]
    fn records_that_break_the_protocol_are_dropped() {
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"protocolVersion":2,"type":"metrics"}"#), None);
        assert_eq!(parse(r#"{"protocolVersion":1,"type":"osd"}"#), None);
        let long = "x".repeat(MOST_FIELD + 1);
        let line = RECORD.replace("English (UK)", &long);
        assert_eq!(parse(&line), None);
        let many = format!(
            r#"{{"protocolVersion":1,"type":"metrics","desktopStateAvailable":true,"inputSources":[{}],"currentInputSource":null}}"#,
            vec![r#"{"type":"xkb","id":"a","shortName":"a","displayName":"A"}"#; MOST_SOURCES + 1]
                .join(",")
        );
        assert_eq!(parse(&many), None);
    }

    #[test]
    fn the_label_is_cut_to_twelve_characters() {
        let line = RECORD.replace(r#""shortName":"en""#, r#""shortName":"abcdefghijklmnop""#);
        let view = parse(&line).unwrap().unwrap().view(false, None, None);
        assert_eq!(view.choices[0].short, "abcdefghijkl");
    }
}
