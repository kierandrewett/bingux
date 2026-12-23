//! Lock requests: Gnoblin's `session` object announces logind's `Lock` and the sleep that logind announces, and Gnoblin starts no
//! locker itself, so the daemon starts the Bingux lock client.

use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const INITIAL_RECONNECT_DELAY: Duration = Duration::from_millis(250);
const MAX_RECONNECT_DELAY: Duration = Duration::from_secs(5);
/// The signals of Gnoblin's `session` object that ask for a locker: logind's `Lock` (`loginctl lock-session`) and the sleep that
/// logind announces (`PrepareForSleep`).
const LOCK_SIGNALS: [&str; 2] = ["lock_requested", "before_sleep"];
const LOCK_UNIT: &str = "bingux-lock.service";

/// Start the thread that answers the session's lock requests: it follows `gnoblinctl --json session watch` and starts the lock
/// client on each signal of [`LOCK_SIGNALS`], and follows it again when the compositor restarts.
pub fn start() {
    thread::spawn(run);
}

fn run() {
    let mut reconnect_delay = INITIAL_RECONNECT_DELAY;
    loop {
        match watch_session_signals(&mut reconnect_delay) {
            Ok(()) => {}
            Err(error) => eprintln!("[bingux-statusd] lock requests unavailable: {error}"),
        }
        thread::sleep(reconnect_delay);
        reconnect_delay = std::cmp::min(reconnect_delay * 2, MAX_RECONNECT_DELAY);
    }
}

fn watch_session_signals(reconnect_delay: &mut Duration) -> Result<(), String> {
    let mut child = Command::new("gnoblinctl")
        .args(["--json", "session", "watch"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("could not run gnoblinctl: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "gnoblinctl has no output".to_owned())?;
    let mut lines = 0_u64;
    for line in BufReader::new(stdout).lines() {
        let line = line.map_err(|error| format!("could not read gnoblinctl: {error}"))?;
        lines += 1;
        if lines == 1 {
            *reconnect_delay = INITIAL_RECONNECT_DELAY;
        }
        if is_lock_request(&line) {
            start_lock_client();
        }
    }
    let status = child
        .wait()
        .map_err(|error| format!("could not wait for gnoblinctl: {error}"))?;
    Err(format!("`gnoblinctl session watch` ended: {status}"))
}

/// Whether one line of `gnoblinctl --json session watch` is a signal that asks for a locker.
fn is_lock_request(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_ok_and(|record| {
        record.get("kind").and_then(Value::as_str) == Some("signalled")
            && record
                .get("signal")
                .and_then(Value::as_str)
                .is_some_and(|signal| LOCK_SIGNALS.contains(&signal))
    })
}

/// Answer a Gnoblin lock request by starting the Bingux lock client. Gnoblin
/// starts no locker itself; the client takes the lock over ext-session-lock-v1.
/// The unit start is a no-op while a lock client is already running, so a
/// second request does not stack lockers.
fn start_lock_client() {
    match Command::new("systemctl")
        .args(["--user", "start", "--no-block", LOCK_UNIT])
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("[bingux-statusd] could not start {LOCK_UNIT}: {status}"),
        Err(error) => {
            eprintln!("[bingux-statusd] could not run systemctl for {LOCK_UNIT}: {error}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_lock_request;
    use serde_json::json;

    #[test]
    fn only_the_sessions_lock_signals_ask_for_a_locker() {
        let signal = |name: &str| {
            json!({"revision": 4, "kind": "signalled", "object": 1, "signal": name, "fields": {}})
                .to_string()
        };
        assert!(is_lock_request(&signal("lock_requested")));
        assert!(is_lock_request(&signal("before_sleep")));
        assert!(!is_lock_request(&signal("after_sleep")));
        assert!(!is_lock_request(&signal("unlock_requested")));
        assert!(!is_lock_request(
            &json!({"kind": "changed", "property": "lock_state", "value": "locked"}).to_string()
        ));
        assert!(!is_lock_request("not json"));
    }
}
