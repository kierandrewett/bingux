//! The icons of the bar's controls cluster: network, volume and Bluetooth (`SystemIndicators.qml`), read from the kernel's
//! files and `wpctl`, on a thread of its own every few seconds. A reading that cannot be made leaves its icon out.

use std::fs;
use std::process::{Command, Stdio};
use std::time::Duration;

use bingux_ui::session_lock::Poster;

use crate::app::Msg;

/// How often the cluster is read again.
const EVERY: Duration = Duration::from_secs(5);

/// The network icon: wireless when a wireless interface is up, wired when another is, offline otherwise. `None` without any
/// interface to speak of.
fn network(root: &str) -> Option<&'static str> {
    let mut any = false;
    let mut wired = false;
    for entry in fs::read_dir(format!("{root}/class/net")).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "lo" {
            continue;
        }
        any = true;
        let up = fs::read_to_string(entry.path().join("operstate"))
            .is_ok_and(|state| state.trim() == "up");
        if !up {
            continue;
        }
        if entry.path().join("wireless").exists() {
            return Some("network-wireless-signal-excellent-symbolic");
        }
        wired = true;
    }
    match (any, wired) {
        (_, true) => Some("network-wired-symbolic"),
        (true, false) => Some("network-offline-symbolic"),
        (false, _) => None,
    }
}

/// The volume icon from the output of `wpctl get-volume`: `Volume: 0.40` or `Volume: 0.40 [MUTED]`.
fn volume_icon(wpctl: &str) -> Option<&'static str> {
    let level: f64 = wpctl.split_whitespace().nth(1)?.parse().ok()?;
    Some(if wpctl.contains("[MUTED]") || level <= 0.0 {
        "audio-volume-muted-symbolic"
    } else if level < 0.34 {
        "audio-volume-low-symbolic"
    } else if level < 0.67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    })
}

/// The Bluetooth icon: shown when an adapter is on and not blocked.
fn bluetooth(root: &str) -> Option<&'static str> {
    fs::read_dir(format!("{root}/class/bluetooth"))
        .ok()?
        .next()?
        .ok()?;
    let blocked = fs::read_dir(format!("{root}/class/rfkill"))
        .ok()?
        .flatten()
        .filter(|entry| {
            fs::read_to_string(entry.path().join("type"))
                .is_ok_and(|kind| kind.trim() == "bluetooth")
        })
        .any(|entry| {
            fs::read_to_string(entry.path().join("state")).is_ok_and(|state| state.trim() != "1")
        });
    (!blocked).then_some("bluetooth-active-symbolic")
}

fn read() -> Vec<String> {
    let mut icons = Vec::new();
    icons.extend(network("/sys").map(str::to_owned));
    let output = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|done| String::from_utf8(done.stdout).ok())
        .unwrap_or_default();
    icons.extend(volume_icon(&output).map(str::to_owned));
    icons.extend(bluetooth("/sys").map(str::to_owned));
    icons
}

/// Reads the cluster now and then every [`EVERY`], and posts each reading.
pub fn watch(poster: Poster<Msg>) {
    std::thread::spawn(move || {
        loop {
            if !poster.post(Msg::Indicators(read())) {
                return;
            }
            std::thread::sleep(EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_icon_follows_the_level_and_the_mute() {
        assert_eq!(
            volume_icon("Volume: 0.00"),
            Some("audio-volume-muted-symbolic")
        );
        assert_eq!(
            volume_icon("Volume: 0.40 [MUTED]"),
            Some("audio-volume-muted-symbolic")
        );
        assert_eq!(
            volume_icon("Volume: 0.20"),
            Some("audio-volume-low-symbolic")
        );
        assert_eq!(
            volume_icon("Volume: 0.50"),
            Some("audio-volume-medium-symbolic")
        );
        assert_eq!(
            volume_icon("Volume: 1.00"),
            Some("audio-volume-high-symbolic")
        );
        assert_eq!(volume_icon(""), None);
        assert_eq!(volume_icon("not a volume"), None);
    }

    #[test]
    fn a_missing_sysfs_leaves_the_icons_out() {
        assert_eq!(network("/nonexistent"), None);
        assert_eq!(bluetooth("/nonexistent"), None);
    }
}
