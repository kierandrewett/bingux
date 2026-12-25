//! Contract tests of the installer plugin: its card and scrim against Gnoblin's test compositor and a daemon that speaks the real
//! protocol (`distro/installer/bingux_installer/protocol.py`): one request line for each connection, events, one terminal line.
//!
//! They assert what pixels cannot show: where the card is for an output's size, that it takes the keyboard, what the daemon hears
//! (the probe, the plan, the cancel) and what the wizard does with what it says (a progress stream, a result, a failure, a lost
//! connection). The daemon is a thread on a socket in a temporary directory, so the plugin's own connection code runs unchanged.
//! What the pages look like is the component tests' and the session test's.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use bingux_shell_host::{LateWaker, Nid, OutputInfo, Say, Stage};
use bingux_shell_installer::client::{Client, UNREACHABLE};
use bingux_shell_installer::content::place;
use bingux_shell_installer::core::Core;
use bingux_shell_installer::exec::{Commands, Programs};
use bingux_shell_installer::plugin::{Config, install};
use bingux_shell_installer::state::ProbeState;
use bingux_shell_installer::wizard::{InstallState, Msg, Page};
use gnoblin::LogLevel;
use serde_json::{Value, json};
use support::Rig;

const OUTPUT: u64 = 40;
const GIB: u64 = 1024 * 1024 * 1024;

/// What the fake daemon heard, by the line.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<Value>>>);

impl Heard {
    fn of(&self, op: &str) -> Vec<Value> {
        self.0
            .lock()
            .expect("lock")
            .iter()
            .filter(|line| line["op"] == op)
            .cloned()
            .collect()
    }
}

/// The daemon: a probe gives one 64 GiB disk; an install streams progress and a log line, then ends by the plan's hostname:
/// `fails` is a `storage_failed` error, `hold` waits in the `validate` phase for a cancel (and then ends `cancelled`), anything
/// else is a result.
/// The plugin thread's log: nothing here reads it.
struct Quiet;

impl Say for Quiet {
    fn say(&self, _: LogLevel, _: &str) {}
}

fn serve(socket: PathBuf) -> (Heard, Arc<AtomicBool>) {
    let listener = UnixListener::bind(&socket).expect("a socket");
    let heard = Heard::default();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (record, flag) = (heard.clone(), Arc::clone(&cancelled));
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else {
                return;
            };
            let (record, flag) = (record.clone(), Arc::clone(&flag));
            thread::spawn(move || {
                let mut reader = BufReader::new(connection.try_clone().expect("a clone"));
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    return;
                }
                let Ok(request) = serde_json::from_str::<Value>(&line) else {
                    return;
                };
                record.0.lock().expect("lock").push(request.clone());
                let mut say = |value: Value| {
                    let _ = writeln!(connection, "{value}");
                };
                match request["op"].as_str() {
                    Some("probe") => say(json!({"event": "result", "data": {
                        "firmware": "uefi", "installer_version": "test",
                        "disks": [{"path": "/dev/vda", "model": "QEMU", "size_bytes": 64 * GIB,
                                   "partition_table": "gpt", "free_bytes": 64 * GIB, "partitions": []}],
                    }})),
                    Some("cancel") => {
                        flag.store(true, Ordering::Release);
                        say(json!({"event": "result", "data": {"cancel_requested": true}}));
                    }
                    Some("install") => {
                        let hostname = request["plan"]["hostname"]
                            .as_str()
                            .unwrap_or("")
                            .to_owned();
                        say(
                            json!({"event": "progress", "phase": "validate", "percent": 5, "message": "Checking the plan"}),
                        );
                        if hostname == "hold" {
                            for _ in 0..600 {
                                if flag.load(Ordering::Acquire) {
                                    say(
                                        json!({"event": "error", "code": "cancelled", "message": "Install cancelled."}),
                                    );
                                    return;
                                }
                                thread::sleep(Duration::from_millis(10));
                            }
                            return;
                        }
                        say(
                            json!({"event": "progress", "phase": "partition", "percent": 40, "message": "Writing the disk"}),
                        );
                        say(json!({"event": "log", "message": "[copy] 12 files"}));
                        if hostname == "fails" {
                            say(
                                json!({"event": "error", "code": "storage_failed", "message": "mkfs failed"}),
                            );
                        } else if hostname == "drops" {
                            // The connection ends with no terminal line.
                        } else {
                            say(json!({"event": "result", "data": {"hostname": hostname}}));
                        }
                    }
                    _ => {}
                }
            });
        }
    });
    (heard, cancelled)
}

struct Fixture {
    rig: Rig,
    core: Rc<RefCell<Core>>,
    heard: Heard,
    late: LateWaker,
    _directory: tempfile::TempDir,
}

fn output() -> OutputInfo {
    OutputInfo {
        id: Nid(OUTPUT),
        connector: "DP-1".to_owned(),
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
        scale: 1.0,
        enabled: true,
        primary: true,
    }
}

fn fixture(with_daemon: bool) -> Fixture {
    let directory = tempfile::tempdir().expect("a directory");
    let socket = directory.path().join("installer.sock");
    let heard = if with_daemon {
        serve(socket.clone()).0
    } else {
        Heard::default()
    };
    let late = LateWaker::new();
    let mut rig = Rig::new(&[(OUTPUT, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let config = Config {
        socket: socket.clone(),
        bar_height: 32.0,
        programs: Programs::default(),
    };
    let (metrics, _, _) = place(&output(), config.bar_height);
    let client = Client::new(socket, late.clone());
    let commands = Commands::new(config.programs.clone(), late.clone(), Box::new(Quiet));
    let core = Rc::new(RefCell::new(Core::new(client, commands, metrics)));
    rig.shell.bind(&late);
    install(&mut rig.shell, &core, &config, &output());
    core.borrow_mut().start();
    rig.start();
    let mut fixture = Fixture {
        rig,
        core,
        heard,
        late,
        _directory: directory,
    };
    fixture.settle();
    fixture
}

impl Fixture {
    fn settle(&mut self) {
        for _ in 0..20 {
            self.rig.advance(Duration::from_millis(25));
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn card(&mut self) -> Nid {
        self.rig.turn();
        self.rig.node("bingux-installer DP-1")
    }

    /// Takes turns until `done` holds or four seconds pass.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Core) -> bool) {
        for _ in 0..160 {
            self.rig.advance(Duration::from_millis(25));
            thread::sleep(Duration::from_millis(10));
            if done(&self.core.borrow()) {
                return;
            }
        }
        let core = self.core.borrow();
        panic!(
            "{what}: the page is {:?}, the probe {:?}, the disk {:?}, the primary button enabled {}, the install {:?}; warnings {:?}",
            core.wizard().page,
            core.wizard().state.probe_state,
            core.wizard().state.disk_path,
            core.wizard().chrome().primary_enabled,
            core.wizard().install.state,
            self.rig.warnings()
        );
    }

    /// Pushes the messages the way the card's own handlers do, wakes the shell for them and lets the card draw what the page now
    /// says: a key goes to the handlers of the last frame, so a button that has just come on takes Return after that frame.
    fn send(&mut self, messages: impl IntoIterator<Item = Msg>) {
        for message in messages {
            self.core.borrow().bus.push(message);
        }
        self.late.wake();
        self.settle();
    }

    fn tap(&mut self, key: &str) {
        let node = self.card();
        self.rig.comp.key(node.0, key, "", true);
        self.rig.comp.key(node.0, key, "", false);
        self.rig.advance(Duration::from_millis(30));
    }

    /// Goes through the pages to the Summary with the hostname `hostname`, the way a person does: Return on the card for the pages
    /// that only ask to go on, and the pages' own answers where a choice is needed.
    fn walk_to_summary(&mut self, hostname: &str) {
        self.until("the probe answered", |core| {
            core.wizard().state.probe_state == ProbeState::Ready
        });
        for page in [
            Page::Keyboard,
            Page::Network,
            Page::Timezone,
            Page::Hostname,
        ] {
            self.tap("Return");
            self.until("the page changed", move |core| core.wizard().page == page);
        }
        self.send([Msg::Hostname(hostname.to_owned())]);
        self.tap("Return");
        self.until("the Disk page", |core| core.wizard().page == Page::Disk);
        self.send([Msg::ChooseDisk("/dev/vda".to_owned())]);
        self.tap("Return");
        self.until("the Storage page", |core| {
            core.wizard().page == Page::Storage
        });
        self.tap("Return");
        self.until("the Account page", |core| {
            core.wizard().page == Page::Account
        });
        self.send([
            Msg::FullName("Alex Morgan".to_owned()),
            Msg::Password("correct horse battery".to_owned()),
            Msg::PasswordConfirm("correct horse battery".to_owned()),
        ]);
        self.tap("Return");
        self.until("the Summary", |core| core.wizard().page == Page::Summary);
    }
}

#[test]
fn the_card_is_the_16_by_9_frame_in_the_kiosk_place_and_takes_the_keyboard() {
    let mut fixture = fixture(true);
    let node = fixture.card();
    let (metrics, _, _) = place(&output(), 32.0);
    let (width, height) = metrics.frame();
    let (x, y) = metrics.origin();
    assert_eq!(fixture.rig.comp.number(node.0, "width"), f64::from(width));
    assert_eq!(fixture.rig.comp.number(node.0, "height"), f64::from(height));
    assert_eq!(fixture.rig.comp.number(node.0, "x"), f64::from(x));
    assert_eq!(fixture.rig.comp.number(node.0, "y"), f64::from(y));
    assert_eq!(
        fixture.rig.stage().focus(),
        Some(node),
        "the card has the keyboard"
    );
    let scrim = fixture.rig.node("bingux-installer-scrim DP-1");
    assert_eq!(
        fixture.rig.comp.number(scrim.0, "width"),
        1920.0,
        "the scrim covers the output"
    );
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_plugin_probes_once_when_it_starts_and_the_answer_makes_the_wizard_ready() {
    let mut fixture = fixture(true);
    fixture.until("the probe answered", |core| {
        core.wizard().state.probe_state == ProbeState::Ready
    });
    assert_eq!(fixture.heard.of("probe").len(), 1);
    assert_eq!(fixture.core.borrow().wizard().state.probe.disks.len(), 1);
    assert_eq!(fixture.core.borrow().wizard().page, Page::Welcome);
}

#[test]
fn a_daemon_that_is_not_there_fails_the_probe_with_the_text_of_the_qml() {
    let mut fixture = fixture(false);
    fixture.until("the probe failed", |core| {
        core.wizard().state.probe_state == ProbeState::Failed
    });
    assert_eq!(
        fixture.core.borrow().wizard().state.probe_error,
        UNREACHABLE
    );
}

#[test]
fn return_walks_the_pages_in_order_and_escape_goes_back() {
    let mut fixture = fixture(true);
    fixture.until("the probe answered", |core| {
        core.wizard().state.probe_state == ProbeState::Ready
    });
    fixture.tap("Return");
    fixture.until("Keyboard", |core| core.wizard().page == Page::Keyboard);
    fixture.tap("Return");
    fixture.until("Network", |core| core.wizard().page == Page::Network);
    fixture.tap("Escape");
    fixture.until("back to Keyboard", |core| {
        core.wizard().page == Page::Keyboard
    });
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_plan_reaches_the_daemon_and_a_result_ends_on_the_finished_page() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("bingux-test");
    fixture.send([Msg::Consent(true)]);
    fixture.tap("Return");
    fixture.until("the Finished page", |core| {
        core.wizard().page == Page::Finished
    });
    let heard = fixture.heard.of("install");
    assert_eq!(heard.len(), 1);
    let plan = &heard[0]["plan"];
    assert_eq!(plan["version"], 2);
    assert_eq!(plan["disk"], "/dev/vda");
    assert_eq!(plan["hostname"], "bingux-test");
    assert_eq!(
        plan["confirm_erase"], "/dev/vda",
        "an erase names the disk it erases"
    );
    assert_eq!(plan["users"][0]["full_name"], "Alex Morgan");
    let core = fixture.core.borrow();
    assert_eq!(core.wizard().install.state, InstallState::Done);
    assert!(
        core.wizard()
            .install
            .log
            .iter()
            .any(|line| line == "[copy] 12 files"),
        "the log keeps the daemon's lines: {:?}",
        core.wizard().install.log
    );
}

#[test]
fn a_failure_ends_on_the_error_page_with_the_daemons_code() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("fails");
    fixture.send([Msg::Consent(true)]);
    fixture.tap("Return");
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    let core = fixture.core.borrow();
    assert_eq!(core.wizard().install.error_code, "storage_failed");
    assert_eq!(core.wizard().install.state, InstallState::Failed);
}

#[test]
fn a_connection_that_ends_without_a_result_is_the_service_stopping() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("drops");
    fixture.send([Msg::Consent(true)]);
    fixture.tap("Return");
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    assert_eq!(
        fixture.core.borrow().wizard().install.error_code,
        "unavailable"
    );
}

#[test]
fn cancel_before_the_commit_reaches_the_daemon_and_ends_cancelled() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("hold");
    fixture.send([Msg::Consent(true)]);
    fixture.tap("Return");
    fixture.until("the Progress page in its validate phase", |core| {
        core.wizard().page == Page::Progress && core.wizard().cancellable()
    });
    fixture.send([Msg::Secondary]);
    fixture.until("the cancel reached the daemon", |_| true);
    let heard = fixture.heard.clone();
    fixture.until("the daemon heard the cancel", move |_| {
        !heard.of("cancel").is_empty()
    });
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    assert_eq!(
        fixture.core.borrow().wizard().install.error_code,
        "cancelled"
    );
}
