//! `bingux-helper launch-application` against real desktop entries in a private data directory.
//!
//! Each test writes entries under a temporary `XDG_DATA_HOME`, runs the built helper as a process, and reads what it printed
//! and what the launched program recorded. No session bus is reachable (`DBUS_SESSION_BUS_ADDRESS` is unset), so a
//! D-Bus activatable entry starts from its `Exec` line, and no application of the machine is touched.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use tempfile::TempDir;

struct Fixture {
    root: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        fs::create_dir(root.path().join("applications")).expect("applications");
        Self { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// An executable script in the fixture.
    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("mode");
        path
    }

    /// A desktop entry `id.desktop` whose `Exec` runs a script with `body`; `extra` is more entry text.
    fn entry(&self, id: &str, body: &str, extra: &str) {
        let script = self.script(&format!("{id}.sh"), body);
        fs::write(
            self.path("applications").join(format!("{id}.desktop")),
            format!(
                "[Desktop Entry]\nType=Application\nName=Test app\nExec={}\n{extra}",
                script.display()
            ),
        )
        .expect("entry");
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bingux-helper"));
        command
            .arg("launch-application")
            .env("XDG_DATA_HOME", self.root.path())
            .env("XDG_DATA_DIRS", self.root.path())
            .env("XDG_RUNTIME_DIR", self.root.path())
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("DESKTOP_STARTUP_ID");
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command()
            .args(arguments)
            .output()
            .expect("the helper runs")
    }
}

fn wait_for(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{} was not written", path.display());
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The `message` of the first `BINGUX_LAUNCH_ERROR` line of `stdout`.
fn error_message(stdout: &str) -> String {
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("BINGUX_LAUNCH_ERROR "))
        .unwrap_or_else(|| panic!("no BINGUX_LAUNCH_ERROR line in {stdout:?}"));
    let value: serde_json::Value = serde_json::from_str(line).expect("the error is JSON");
    value["message"].as_str().expect("a message").to_owned()
}

#[test]
fn an_application_id_launches_with_and_without_the_extension() {
    let fixture = Fixture::new();
    let record = fixture.path("record");
    fixture.entry(
        "org.test.desktop",
        &format!("echo started > {}", record.display()),
        "",
    );
    for identity in ["org.test.desktop", "org.test.desktop.desktop"] {
        let _ = fs::remove_file(&record);
        let output = fixture.run(&["--", identity]);
        assert!(
            output.status.success(),
            "{identity}: {}",
            text(&output.stderr)
        );
        assert_eq!(wait_for(&record).trim(), "started");
    }
}

#[test]
fn a_missing_entry_is_reported_on_stdout_and_stderr() {
    let fixture = Fixture::new();
    let output = fixture.run(&["bingux-no-such-test-app-984a5"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The installed desktop entry could not be found."
    );
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("Could not launch bingux-no-such-test-app-984a5: "),
        "{stderr}"
    );
}

#[test]
fn an_entry_that_exists_but_cannot_start_says_so() {
    let fixture = Fixture::new();
    fs::write(
        fixture.path("applications/broken.desktop"),
        "[Desktop Entry]\nType=Application\nName=Broken\nExec=/nonexistent/program\nTryExec=/nonexistent/program\n",
    )
    .expect("entry");
    let output = fixture.run(&["broken"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The desktop entry exists, but it is invalid or its executable is unavailable."
    );
}

#[test]
fn the_path_of_a_desktop_file_that_is_not_there_is_a_failed_launch_not_a_usage_error() {
    let fixture = Fixture::new();
    let output = fixture.run(&["/nonexistent/Missing.desktop"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The desktop entry could not be found."
    );
}

#[test]
fn an_id_with_a_path_is_a_usage_error_not_a_failed_launch() {
    let fixture = Fixture::new();
    let output = fixture.run(&["../invalid"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("Expected a desktop entry ID"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert!(!text(&output.stdout).contains("BINGUX_LAUNCH_ERROR"));
}

#[test]
fn a_launch_timeout_is_a_failure_named_for_the_application() {
    let fixture = Fixture::new();
    fixture.entry("timeout", "true", "");
    let output = fixture.run(&["--report-timeout", "timeout"]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = text(&output.stdout);
    assert!(
        error_message(&stdout)
            .starts_with("No application window appeared before the launch timeout."),
        "{stdout}"
    );
    assert!(text(&output.stderr).contains("Could not launch Test app: "));
}

#[test]
fn a_desktop_action_launches_and_an_unknown_one_is_refused() {
    let fixture = Fixture::new();
    let record = fixture.path("record");
    fixture.entry(
        "actions",
        "echo main > /dev/null",
        &format!(
            "Actions=new-window;\n[Desktop Action new-window]\nName=New window\nExec={}\n",
            fixture
                .script("window.sh", &format!("echo window > {}", record.display()))
                .display()
        ),
    );
    let output = fixture.run(&["--action=new-window", "--", "actions"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(wait_for(&record).trim(), "window");
    let _ = fs::remove_file(&record);
    // `--new-window` is the action of that name when the entry has one.
    let output = fixture.run(&["--new-window", "actions"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(wait_for(&record).trim(), "window");

    let output = fixture.run(&["--action", "nope", "actions"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The desktop action 'nope' is not available."
    );
}

#[test]
fn a_program_that_fails_at_once_is_a_failed_launch() {
    let fixture = Fixture::new();
    fixture.entry("fails", "exit 3", "");
    let output = fixture.run(&["fails"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The application exited with code 3. Diagnostic output is in the user journal (bingux-app-launch)."
    );
}

#[test]
fn a_program_that_hands_off_and_exits_cleanly_is_a_launch() {
    let fixture = Fixture::new();
    fixture.entry("hands-off", "exit 0", "");
    let output = fixture.run(&["hands-off"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn only_the_token_of_the_gesture_reaches_the_application() {
    let fixture = Fixture::new();
    let record = fixture.path("record");
    fixture.entry(
        "token",
        &format!(
            "echo \"${{XDG_ACTIVATION_TOKEN:-none}}|${{DESKTOP_STARTUP_ID:-none}}\" > {}",
            record.display()
        ),
        "StartupNotify=true\n",
    );
    let output = fixture.run(&["--activation-token=GESTURE", "token"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(wait_for(&record).trim(), "GESTURE|GESTURE");

    // A token the launcher itself inherited is not passed on.
    let _ = fs::remove_file(&record);
    let output = fixture
        .command()
        .env("XDG_ACTIVATION_TOKEN", "INHERITED")
        .env("DESKTOP_STARTUP_ID", "INHERITED")
        .arg("token")
        .output()
        .expect("the helper runs");
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(wait_for(&record).trim(), "none|none");
}

#[test]
fn a_steam_shortcut_has_no_actions_and_no_timeout_report() {
    let fixture = Fixture::new();
    let output = fixture.run(&["--action=x", "steam_app_730"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "Steam shortcuts do not provide desktop actions."
    );
    let output = fixture.run(&["--report-timeout", "steam_app_730"]);
    assert!(error_message(&text(&output.stdout)).starts_with("No application window appeared"));
}

#[test]
fn the_result_file_holds_the_exit_code_and_the_last_error() {
    let fixture = Fixture::new();
    let result = fixture.path("result.json");
    let output = fixture.run(&[
        "--host-launch",
        &format!("--feedback-file={}", result.display()),
        "bingux-no-such-test-app-984a5",
    ]);
    assert_eq!(output.status.code(), Some(1));
    let outcome: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&result).expect("the result")).expect("JSON");
    assert_eq!(outcome["code"], 1);
    assert_eq!(outcome["error"]["name"], "bingux-no-such-test-app-984a5");
    assert_eq!(
        outcome["error"]["message"],
        "The installed desktop entry could not be found."
    );
    assert!(!fixture.path("result.tmp").exists());

    let result = fixture.path("ok.json");
    fixture.entry("fine", "exit 0", "");
    let output = fixture.run(&[
        "--host-launch",
        &format!("--feedback-file={}", result.display()),
        "fine",
    ]);
    assert!(output.status.success());
    let outcome: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&result).expect("the result")).expect("JSON");
    assert_eq!(outcome, serde_json::json!({"code": 0, "error": null}));
}

/// A `systemd-run` that runs `body` with the arguments it was given, first in `PATH`.
fn fake_systemd_run(fixture: &Fixture, body: &str) -> String {
    let directory = fixture.path("fake-bin");
    fs::create_dir_all(&directory).expect("bin");
    let script = directory.join("systemd-run");
    fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("mode");
    format!(
        "{}:{}",
        directory.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// The `--feedback-file` of a `systemd-run` command line, as shell.
const FIND_FEEDBACK: &str =
    "while [ $# -gt 0 ]; do [ \"$1\" = --feedback-file ] && f=$2; shift; done";

#[test]
fn a_dock_launch_returns_what_the_host_launch_wrote() {
    let fixture = Fixture::new();
    let path = fake_systemd_run(
        &fixture,
        &format!(
            "{FIND_FEEDBACK}\necho '{{\"code\":1,\"error\":{{\"name\":\"X\",\"message\":\"boom\"}}}}' > \"$f\""
        ),
    );
    let output = fixture
        .command()
        .env("PATH", &path)
        .args(["--dock-feedback", "--", "x.desktop"])
        .output()
        .expect("the helper runs");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(error_message(&text(&output.stdout)), "boom");

    let path = fake_systemd_run(
        &fixture,
        &format!("{FIND_FEEDBACK}\necho '{{\"code\":0,\"error\":null}}' > \"$f\""),
    );
    let output = fixture
        .command()
        .env("PATH", &path)
        .args(["--dock-feedback", "x.desktop"])
        .output()
        .expect("the helper runs");
    assert!(output.status.success());
    assert!(!text(&output.stdout).contains("BINGUX_LAUNCH_ERROR"));
}

#[test]
fn a_user_manager_that_refuses_the_unit_gets_a_launch_in_the_current_session() {
    let fixture = Fixture::new();
    let record = fixture.path("record");
    fixture.entry(
        "fallback",
        &format!("echo fallback > {}", record.display()),
        "",
    );
    let path = fake_systemd_run(&fixture, "echo 'No space left on device'; exit 1");
    for flag in ["--dock-feedback", "--notify-errors"] {
        let _ = fs::remove_file(&record);
        let output = fixture
            .command()
            .env("PATH", &path)
            .args([flag, "fallback"])
            .output()
            .expect("the helper runs");
        assert!(output.status.success(), "{flag}: {}", text(&output.stderr));
        assert_eq!(wait_for(&record).trim(), "fallback");
    }
}

#[test]
fn a_user_manager_that_does_not_answer_is_reported_after_five_seconds() {
    let fixture = Fixture::new();
    let path = fake_systemd_run(&fixture, "exec sleep 30");
    let started = Instant::now();
    let output = fixture
        .command()
        .env("PATH", &path)
        .args(["--dock-feedback", "x.desktop"])
        .output()
        .expect("the helper runs");
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The host application launcher did not respond. It may be blocked by a full filesystem."
    );
}

#[test]
fn a_dock_launch_with_no_answer_file_says_the_launcher_did_not_respond() {
    let fixture = Fixture::new();
    let path = fake_systemd_run(&fixture, "exit 0");
    let output = fixture
        .command()
        .env("PATH", &path)
        .args(["--dock-feedback", "x.desktop"])
        .output()
        .expect("the helper runs");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_message(&text(&output.stdout)),
        "The application launcher did not respond. The app may still be starting."
    );
}
