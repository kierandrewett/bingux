//! A read-only network status for the corner of the greeter: wired, Wi-Fi or offline, from NetworkManager's own client
//! (`greeter/BsmNetworkIndicator.qml`). The greeter cannot join networks; that needs a user session. Nothing is shown when
//! `nmcli` is missing.
//!
//! The only process the greeter starts: `nmcli --terse --fields TYPE,STATE device status` once and again at each line of
//! `nmcli monitor`, which prints a line for every change.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use bingux_ui::desktop::NetworkState;

/// How long to wait before starting `nmcli monitor` again after it ended.
const RESTART: Duration = Duration::from_secs(5);

/// What `nmcli --terse --fields TYPE,STATE device status` printed, a `TYPE:STATE` line for each device (`ethernet:connected`):
/// wired when an Ethernet device is connected, else Wi-Fi when a Wi-Fi device is, else offline.
pub fn parse(output: &str) -> NetworkState {
    let mut state = NetworkState::Offline;
    for line in output.lines() {
        let mut parts = line.split(':');
        let (Some(kind), Some(status)) = (parts.next(), parts.next()) else {
            continue;
        };
        if status != "connected" {
            continue;
        }
        match kind {
            "ethernet" => state = NetworkState::Wired,
            "wifi" if state != NetworkState::Wired => state = NetworkState::Wifi,
            _ => {}
        }
    }
    state
}

/// Asks NetworkManager now. `None` when `nmcli` cannot be run.
fn query() -> Option<NetworkState> {
    let output = Command::new("nmcli")
        .args(["--terse", "--fields", "TYPE,STATE", "device", "status"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(parse(&String::from_utf8_lossy(&output.stdout)))
}

/// Reports the network now and at every change, on a thread of its own, until `report` says nobody listens. Ends at once when
/// `nmcli` is not there.
pub fn watch(report: impl Fn(NetworkState) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let Some(first) = query() else {
            return;
        };
        if !report(first) {
            return;
        }
        loop {
            let Ok(mut monitor) = Command::new("nmcli")
                .arg("monitor")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            if let Some(stdout) = monitor.stdout.take() {
                for _ in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(state) = query()
                        && !report(state)
                    {
                        let _ = monitor.kill();
                        return;
                    }
                }
            }
            let _ = monitor.wait();
            std::thread::sleep(RESTART);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wired_beats_wi_fi_and_anything_else_is_offline() {
        assert_eq!(
            parse("ethernet:connected\nwifi:connected\n"),
            NetworkState::Wired
        );
        assert_eq!(
            parse("wifi:connected\nethernet:disconnected\n"),
            NetworkState::Wifi
        );
        assert_eq!(
            parse("wifi:connected\nethernet:connected\n"),
            NetworkState::Wired
        );
        assert_eq!(
            parse("wifi:disconnected\nloopback:connected (externally)\n"),
            NetworkState::Offline
        );
        assert_eq!(parse(""), NetworkState::Offline);
        assert_eq!(parse("garbage\n"), NetworkState::Offline);
    }
}
