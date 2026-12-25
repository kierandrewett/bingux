//! The card follows `bingux.toml` while it runs (`BinguxPreferences.qml:259-266`): a change of `desktop.control_layout` or
//! `desktop.control_order` reaches the model without a restart.
//!
//! `bingux-config` finds the file through `XDG_CONFIG_HOME`, which a test cannot set (the workspace denies unsafe code), so the
//! case runs in a child process of this test binary that the parent gives a private configuration directory.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::process::Command;
use std::time::{Duration, Instant};

use bingux_shell_control_centre::model::{Hub, Model};
use bingux_shell_control_centre::plugin::Plugin;
use support::Rig;

const FIRST: &str = "[desktop]\n";
const SECOND: &str = "[desktop]\ncontrol_order = [\"bluetooth\", \"network\"]\n\n[desktop.control_layout]\nversion = 1\n\n[desktop.control_layout.groups]\ncontrol-centre = [\"controls-tiles\", \"controls-header\"]\ncontrols-header = [\"control-lock\"]\ncontrols-audio = []\n";

#[test]
fn a_change_of_the_file_while_the_card_runs_reaches_the_model() {
    let directory = tempfile::tempdir().expect("a directory");
    let config = directory.path().join("bingux");
    std::fs::create_dir_all(&config).expect("the config directory");
    std::fs::write(config.join("bingux.toml"), FIRST).expect("the first file");
    let output = Command::new(std::env::current_exe().expect("this binary"))
        .args(["--exact", "case", "--nocapture", "--test-threads=1"])
        .env("XDG_CONFIG_HOME", directory.path())
        .env("LIVE_CASE", "1")
        .output()
        .expect("the child ran");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The child of the case above.
#[test]
fn case() {
    if std::env::var("LIVE_CASE").is_err() {
        return;
    }
    let mut rig = Rig::new(&[(30, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let hub = Hub::new(Model::new());
    let state = std::env::temp_dir().join("bingux-cc-live");
    let plugin = Plugin::new(None, hub.clone(), state);
    plugin.install(&mut rig.shell);
    rig.start();
    rig.turn();
    plugin.reload_prefs();
    assert_eq!(
        hub.model.data.peek().groups.sections.len(),
        6,
        "the default"
    );
    let file = bingux_config::config_path();
    std::fs::write(&file, SECOND).expect("the second file");
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        rig.turn();
        let data = hub.model.data.peek().clone();
        if data.groups.sections == ["controls-tiles", "controls-header"] {
            assert_eq!(data.groups.header, ["control-lock"]);
            assert_eq!(data.order, ["bluetooth", "network"]);
            return;
        }
        assert!(
            Instant::now() < end,
            "the model never followed the file: {:?}",
            data.groups
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
