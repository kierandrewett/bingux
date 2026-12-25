//! The one-time layout import against fixture `bingux.toml` files: with the keys missing, with them present, and after an import.
//!
//! `bingux-config` finds the file through `XDG_CONFIG_HOME`, and a test cannot set an environment variable (the workspace denies
//! unsafe code), so each case runs in a child process of this test binary that the parent gives a private configuration
//! directory. `case` is the child: it does nothing unless the parent started it.

use std::process::Command;

use bingux_shell_control_centre::import::{self, Parts};
use bingux_shell_control_centre::model::Shown;
use serde_json::json;

const MISSING: &str = "[desktop]\n";
const IMPORTED_WITHOUT_GROUPS: &str = "[desktop]\nlayout_version = 1\n\n[desktop.dock_apps]\npinned_apps = [\"kept\"]\norder = [\"kept\"]\n";

fn parts() -> Parts {
    Parts {
        dock: json!({
            "ready": true,
            "pinnedApps": ["files", "terminal"],
            "order": ["terminal", "files"],
            "applications": [],
        }),
        sidebar: json!({ "edge": "left", "open": false, "contentType": "notes" }),
    }
}

fn run_case(name: &str, fixture: &str) -> (String, std::process::Output) {
    let directory = tempfile::tempdir().expect("a directory");
    let config = directory.path().join("bingux");
    std::fs::create_dir_all(&config).expect("the config directory");
    std::fs::write(config.join("bingux.toml"), fixture).expect("the fixture");
    std::fs::write(
        config.join("top-bar.ini"),
        "[General]\norder=\"tray,capture,notifications\"\n",
    )
    .expect("the bar's order");
    let output = Command::new(std::env::current_exe().expect("this binary"))
        .args(["--exact", "case", "--nocapture", "--test-threads=1"])
        .env("XDG_CONFIG_HOME", directory.path())
        .env("IMPORT_CASE", name)
        .output()
        .expect("the child ran");
    let after = std::fs::read_to_string(config.join("bingux.toml")).expect("the file");
    (after, output)
}

fn passed(output: &std::process::Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_file_with_no_layout_gets_the_layout_the_session_runs_with() {
    let (after, output) = run_case("missing", MISSING);
    passed(&output);
    assert!(after.contains("layout_version = 1"), "{after}");
}

#[test]
fn a_file_that_has_the_layout_is_left_alone() {
    let (_, output) = run_case("present", MISSING);
    passed(&output);
}

#[test]
fn a_file_imported_without_the_control_groups_gets_only_those() {
    let (after, output) = run_case("groups", IMPORTED_WITHOUT_GROUPS);
    passed(&output);
    assert!(after.contains("kept"), "{after}");
}

/// The child of the cases above.
#[test]
fn case() {
    let Ok(name) = std::env::var("IMPORT_CASE") else {
        return;
    };
    let order = std::fs::read_to_string(bingux_config::bar_order_path())
        .map(|text| bingux_config::bar_order(&text))
        .expect("the bar's order");
    let shown = Shown::default();
    let load = || bingux_config::load().expect("a readable file");
    let configuration = bingux_config::config_dir();
    match name.as_str() {
        "missing" => {
            assert!(import::needed(&load().config.desktop));
            let snapshot = import::snapshot(&load(), shown, &order, &parts());
            import::write(&snapshot).expect("the import writes");
            let desktop = load().config.desktop;
            assert!(!import::needed(&desktop), "the layout is in the file now");
            assert_eq!(desktop.layout_version, 1);
            let apps = desktop.dock_apps.expect("the dock's layout");
            assert_eq!(apps.pinned_apps, ["files", "terminal"]);
            assert_eq!(apps.order, ["terminal", "files"]);
            assert_eq!(desktop.sidebar_edge.as_deref(), Some("left"));
            let chosen = desktop.control_centre.expect("the optional tiles");
            assert!(chosen.vpn && chosen.dnd && !chosen.night_light);
            let layout = desktop.layout.expect("the bar's layout");
            assert_eq!(
                layout["top-right"],
                [
                    "tray",
                    "capture",
                    "notifications",
                    "privacy",
                    "metrics",
                    "keyboard",
                    "overflow",
                    "controls"
                ],
                "the bar's saved order first, then the rest in the default order"
            );
            assert_eq!(layout["sidebar"].len(), 6);
            assert!(desktop.control_layout.is_some());
            assert!(
                configuration.join("layout-before-import.json").is_file(),
                "what was there is kept"
            );
        }
        "present" => {
            let snapshot = import::snapshot(&load(), shown, &order, &parts());
            import::write(&snapshot).expect("the first import");
            let before = std::fs::read_to_string(configuration.join("bingux.toml")).expect("file");
            assert!(!import::needed(&load().config.desktop));
            // Another snapshot, another dock: nothing of it is written over the layout that is there.
            let mut other = parts();
            other.dock = json!({ "ready": true, "pinnedApps": ["other"], "order": ["other"] });
            let snapshot = import::snapshot(&load(), shown, &order, &other);
            import::write(&snapshot).expect("the second import is a no-op");
            let after = std::fs::read_to_string(configuration.join("bingux.toml")).expect("file");
            assert_eq!(before, after);
        }
        "groups" => {
            assert!(
                import::needed(&load().config.desktop),
                "no control groups yet"
            );
            let snapshot = import::snapshot(&load(), shown, &order, &parts());
            import::write(&snapshot).expect("the import writes");
            let desktop = load().config.desktop;
            assert!(desktop.control_layout.is_some());
            let apps = desktop.dock_apps.expect("the dock's layout");
            assert_eq!(
                apps.pinned_apps,
                ["kept"],
                "an earlier import's pins are not replaced"
            );
            assert!(
                configuration
                    .join("control-layout-before-import.json")
                    .is_file()
            );
        }
        other => panic!("no case {other}"),
    }
}
