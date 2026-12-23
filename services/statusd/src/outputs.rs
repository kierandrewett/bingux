//! The outputs an OSD card can appear on: Gnoblin's `output` objects, read with `gnoblinctl --json output list`.
//!
//! Volume and microphone feedback is for every output, and nothing in the audio server says which exist, so each request asks
//! the compositor. The read happens on the audio watcher's thread, once per change a person made, so it never delays the
//! metrics feed, and what it read is not kept: an output that was unplugged a second ago is not named.

use bingux_statusd::{OsdRequest, audio::Feedback};
use serde_json::Value;
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

/// How long `gnoblinctl` has to answer before the request is dropped.
const LIST_TIMEOUT: Duration = Duration::from_secs(3);
/// The most `gnoblinctl output list` may print: far more than any desk of monitors needs.
const MOST_LIST_BYTES: u64 = 4 * 1024 * 1024;

/// One OSD request for each output that is on, each its own monitor: feedback for the default output or input is for every output.
///
/// # Errors
///
/// The outputs cannot be read (see [`enabled`]).
pub fn requests(feedback: &Feedback) -> Result<Vec<OsdRequest>, String> {
    Ok(requests_for(&enabled()?, feedback))
}

fn requests_for(names: &[String], feedback: &Feedback) -> Vec<OsdRequest> {
    names
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            OsdRequest::new(
                i32::try_from(index).ok()?,
                vec![name.clone()],
                feedback.icon.clone(),
                feedback.label.clone(),
                feedback.level,
                feedback.max_level,
            )
        })
        .collect()
}

/// The connector names of the outputs that are on, in the order Gnoblin lists them.
///
/// # Errors
///
/// `gnoblinctl` is missing, the compositor does not answer within [`LIST_TIMEOUT`], or its answer is not an output list.
pub fn enabled() -> Result<Vec<String>, String> {
    let mut child = Command::new("gnoblinctl")
        .args(["--json", "output", "list"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("could not run gnoblinctl: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "gnoblinctl has no output".to_owned())?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        let read = stdout.take(MOST_LIST_BYTES + 1).read_to_end(&mut text);
        let _ = sender.send(read.map(|_| text));
    });
    let text = match receiver.recv_timeout(LIST_TIMEOUT) {
        Ok(Ok(text)) if text.len() as u64 <= MOST_LIST_BYTES => text,
        Ok(Ok(_)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("`gnoblinctl output list` printed too much".to_owned());
        }
        Ok(Err(error)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("could not read gnoblinctl: {error}"));
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("`gnoblinctl output list` did not answer".to_owned());
        }
    };
    let status = child
        .wait()
        .map_err(|error| format!("could not wait for gnoblinctl: {error}"))?;
    if !status.success() {
        return Err(format!("`gnoblinctl output list` failed: {status}"));
    }
    parse(&text)
}

/// The connector names in one `gnoblinctl --json output list` answer: the `name` of each object whose `enabled` is not false.
fn parse(text: &[u8]) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_slice(text)
        .map_err(|error| format!("`gnoblinctl output list` is not JSON: {error}"))?;
    let objects = value
        .get("objects")
        .and_then(Value::as_array)
        .ok_or_else(|| "`gnoblinctl output list` has no object list".to_owned())?;
    let mut names = Vec::new();
    for object in objects {
        let properties = object.get("properties").unwrap_or(object);
        if properties.get("enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let name = properties
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "an output of `gnoblinctl output list` has no name".to_owned())?;
        if !names.iter().any(|seen| seen == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::{parse, requests_for};
    use bingux_statusd::{audio::Feedback, osd_json};

    #[test]
    fn names_the_outputs_that_are_on_in_listing_order() {
        let list = br#"{"objects":[
            {"id":6,"type":"gnoblin.output","properties":{"name":"DP-1","enabled":true,"width":1920}},
            {"id":7,"type":"gnoblin.output","properties":{"name":"HDMI-A-1","enabled":false}},
            {"id":8,"type":"gnoblin.output","properties":{"name":"eDP-1"}}
        ]}"#;
        assert_eq!(parse(list).unwrap(), ["DP-1", "eDP-1"]);
    }

    #[test]
    fn a_session_with_no_output_has_no_names() {
        assert_eq!(parse(br#"{"objects":[]}"#).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn an_answer_that_is_not_an_output_list_is_an_error() {
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"state":"running"}"#).is_err());
        assert!(parse(br#"{"objects":[{"id":1,"properties":{"enabled":true}}]}"#).is_err());
    }

    #[test]
    fn feedback_is_one_request_for_each_output() {
        let feedback = Feedback {
            icon: "audio-volume-high-symbolic".to_owned(),
            label: "Speakers".to_owned(),
            level: 0.75,
            max_level: 1.0,
        };
        let names = ["DP-1".to_owned(), "eDP-1".to_owned()];
        let records: Vec<String> = requests_for(&names, &feedback)
            .iter()
            .map(|request| osd_json(request).unwrap())
            .collect();
        assert_eq!(
            records,
            [
                "{\"protocolVersion\":2,\"type\":\"osd\",\"monitorIndex\":0,\"outputNames\":[\"DP-1\"],\"icon\":\"audio-volume-high-symbolic\",\"label\":\"Speakers\",\"level\":0.75,\"maxLevel\":1.0}\n",
                "{\"protocolVersion\":2,\"type\":\"osd\",\"monitorIndex\":1,\"outputNames\":[\"eDP-1\"],\"icon\":\"audio-volume-high-symbolic\",\"label\":\"Speakers\",\"level\":0.75,\"maxLevel\":1.0}\n",
            ]
        );
        assert!(requests_for(&[], &feedback).is_empty());
    }
}
