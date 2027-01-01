//! Contract tests of the installer plugin: its card and scrim against Gnoblin's test compositor and a daemon that speaks the real
//! protocol (`distro/installer/bingux_installer/protocol.py`): one request line for each connection, events, one terminal line.
//!
//! They assert what pixels cannot show: where the card is for an output's size, that it takes the keyboard, what the daemon hears
//! (the probe, the plan, the cancel) and what the wizard does with what it says (a progress stream, a result, a failure, a lost
//! connection). The daemon is a thread on a socket in a temporary directory, so the plugin's own connection code runs unchanged.
//! What the pages look like is the component tests' and the session test's.
//!
//! The daemon answers by the computer name of the plan it is given (the wizard's own state, so nothing in the plugin is special
//! for a test): `fails`, `drops`, `hold`, `commit`, `late`, `flaky`, `e-CODE` (an error in the validate phase), `p-CODE` (in
//! the preflight phase) and `w-CODE` (after the commit and the partition phase); any other name gets a result.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
use bingux_shell_installer::state::Storage;
use bingux_shell_installer::wizard::{InstallState, Msg, Page};
use gnoblin::LogLevel;
use serde_json::{Value, json};
use support::Rig;

const OUTPUT: u64 = 40;
const GIB: u64 = 1024 * 1024 * 1024;

/// What the fake daemon heard, by the line, and the switches the tests turn.
#[derive(Clone, Default)]
struct Heard {
    lines: Arc<Mutex<Vec<Value>>>,
    /// A cancel that was accepted.
    cancelled: Arc<AtomicBool>,
    /// The commit phase was told: a cancel is refused from here on.
    committed: Arc<AtomicBool>,
    /// A `late` install has told the validate phase and waits for a cancel to come, which the daemon then refuses.
    late: Arc<AtomicBool>,
    /// Lets a `commit` or `late` install end with its result.
    release: Arc<AtomicBool>,
    installs: Arc<AtomicUsize>,
}

impl Heard {
    fn of(&self, op: &str) -> Vec<Value> {
        self.lines
            .lock()
            .expect("lock")
            .iter()
            .filter(|line| line["op"] == op)
            .cloned()
            .collect()
    }

    /// Waits up to three seconds for `flag`.
    fn wait(flag: &AtomicBool) {
        for _ in 0..300 {
            if flag.load(Ordering::Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// What a probe answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Probing {
    /// One empty 64 GiB disk, and the capabilities the daemon sends when it has none to add (erase only).
    Plain,
    /// `/dev/vda` as in `Plain`, and `/dev/vdb`: a 200 GiB GPT disk with a Windows on it, an EFI partition, a shrinkable Linux
    /// partition and 24 GiB free, with every storage mode, file system, swap and encryption on offer.
    Rich,
    /// The first probe is an error (`busy`); the later ones are `Plain`.
    BusyOnce,
}

/// The daemon: a probe gives the disks of `probing`; an install streams progress and a log line, then ends by the plan's hostname:
/// `fails` is a `storage_failed` error, `hold` waits in the `validate` phase for a cancel (and then ends `cancelled`), `drops`
/// ends the connection after the partition phase, `commit` tells the commit phase and waits to be released, `late` waits in
/// the validate phase for a cancel and refuses it as the commit phase begins, `flaky` fails once and then works, `e-CODE`,
/// `p-CODE` and `w-CODE` end with the error CODE (hyphens for underscores) in the validate, the preflight or the partition phase;
/// anything else is a result.
/// The plugin thread's log: nothing here reads it.
struct Quiet;

impl Say for Quiet {
    fn say(&self, _: LogLevel, _: &str) {}
}

const WINDOWS: &str = "Windows 11";

fn probe_result(probing: Probing) -> Value {
    let vda = json!({"path": "/dev/vda", "model": "QEMU", "size_bytes": 64 * GIB,
        "partition_table": "gpt", "free_bytes": 64 * GIB, "partitions": []});
    if probing == Probing::Rich {
        let vdb = json!({"path": "/dev/vdb", "model": "Samsung SSD", "size_bytes": 200 * GIB,
        "partition_table": "gpt", "free_bytes": 24 * GIB, "other_os": [WINDOWS],
        "partitions": [
            {"path": "/dev/vdb1", "fstype": "vfat", "size_bytes": GIB / 2, "min_bytes": null,
             "shrinkable": false, "os": null, "mountpoint": null},
            {"path": "/dev/vdb2", "fstype": "ext4", "size_bytes": 100 * GIB, "min_bytes": 20 * GIB,
             "shrinkable": true, "os": "Debian", "mountpoint": null},
        ]});
        json!({"event": "result", "data": {
            "firmware": "uefi", "installer_version": "test", "disks": [vda, vdb],
            "capabilities": {
                "storage_modes": ["erase", "free_space", "alongside", "manual"],
                "filesystems": ["ext4", "btrfs", "xfs"], "swap": ["none", "zram", "file", "partition"],
                "encryption": {"uefi": true, "bios": true}, "dual_boot": false},
        }})
    } else {
        json!({"event": "result", "data": {
            "firmware": "uefi", "installer_version": "test", "disks": [vda],
        }})
    }
}

/// What a connection of the fake daemon does with one request.
fn answer(
    request: &Value,
    heard: &Heard,
    probing: Probing,
    probes: &AtomicUsize,
    say: &mut dyn FnMut(Value),
) {
    match request["op"].as_str() {
        Some("probe") => {
            if probing == Probing::BusyOnce && probes.fetch_add(1, Ordering::AcqRel) == 0 {
                say(
                    json!({"event": "error", "code": "busy", "message": "another install is running"}),
                );
            } else {
                say(probe_result(probing));
            }
        }
        Some("cancel") => {
            if heard.committed.load(Ordering::Acquire) || heard.late.load(Ordering::Acquire) {
                heard.committed.store(true, Ordering::Release);
                say(
                    json!({"event": "error", "code": "cancel_refused_after_commit",
                    "message": "the disk is already being modified; cancel is refused"}),
                );
            } else {
                heard.cancelled.store(true, Ordering::Release);
                say(json!({"event": "result", "data": {"cancel_requested": true}}));
            }
        }
        Some("install") => run_install(request, heard, say),
        _ => {}
    }
}

fn progress(say: &mut dyn FnMut(Value), phase: &str, percent: u32, message: &str) {
    say(json!({"event": "progress", "phase": phase, "percent": percent, "message": message}));
}

fn run_install(request: &Value, heard: &Heard, say: &mut dyn FnMut(Value)) {
    let hostname = request["plan"]["hostname"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let count = heard.installs.fetch_add(1, Ordering::AcqRel) + 1;
    progress(say, "validate", 5, "Checking the plan");
    if hostname == "hold" {
        for _ in 0..600 {
            if heard.cancelled.load(Ordering::Acquire) {
                say(
                    json!({"event": "error", "code": "cancelled", "message": "Install cancelled."}),
                );
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        return;
    }
    if let Some(code) = hostname.strip_prefix("e-") {
        say(json!({"event": "error", "code": code.replace('-', "_"), "message": "refused"}));
        return;
    }
    if let Some(code) = hostname.strip_prefix("p-") {
        progress(say, "preflight", 10, "Planning the layout");
        say(
            json!({"event": "error", "code": code.replace('-', "_"), "message": "refused in preflight"}),
        );
        return;
    }
    if hostname == "late" {
        // The person pressed Cancel while the card still offered it: the daemon has begun the commit by the time the cancel is
        // read, and refuses it.
        heard.late.store(true, Ordering::Release);
        for _ in 0..300 {
            if !heard.of("cancel").is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    if hostname == "commit" || hostname == "late" {
        heard.committed.store(true, Ordering::Release);
        progress(say, "commit", 20, "Committing");
        Heard::wait(&heard.release);
        say(json!({"event": "result", "data": {"hostname": hostname}}));
        return;
    }
    progress(say, "partition", 40, "Writing the disk");
    say(json!({"event": "log", "message": "[copy] 12 files"}));
    if let Some(code) = hostname.strip_prefix("w-") {
        say(
            json!({"event": "error", "code": code.replace('-', "_"), "message": "failed after the commit"}),
        );
    } else if hostname == "fails" || (hostname == "flaky" && count == 1) {
        say(json!({"event": "error", "code": "storage_failed", "message": "mkfs failed"}));
    } else if hostname == "drops" {
        // The connection ends with no terminal line.
    } else {
        say(json!({"event": "result", "data": {"hostname": hostname}}));
    }
}

impl Heard {
    /// Hears on `socket` until the process ends.
    fn serve(socket: PathBuf, probing: Probing) -> Heard {
        let listener = UnixListener::bind(&socket).expect("a socket");
        let heard = Heard::default();
        let record = heard.clone();
        let probes = Arc::new(AtomicUsize::new(0));
        thread::spawn(move || {
            for connection in listener.incoming() {
                let Ok(mut connection) = connection else {
                    return;
                };
                let (record, probes) = (record.clone(), Arc::clone(&probes));
                thread::spawn(move || {
                    let mut reader = BufReader::new(connection.try_clone().expect("a clone"));
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let Ok(request) = serde_json::from_str::<Value>(&line) else {
                        return;
                    };
                    record.lines.lock().expect("lock").push(request.clone());
                    let mut say = |value: Value| {
                        let _ = writeln!(connection, "{value}");
                    };
                    answer(&request, &record, probing, &probes, &mut say);
                });
            }
        });
        heard
    }
}

/// What a fixture is made of.
struct Options {
    daemon: bool,
    probing: Probing,
    programs: Programs,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            daemon: true,
            probing: Probing::Plain,
            programs: Programs::default(),
        }
    }
}

struct Fixture {
    rig: Rig,
    core: Rc<RefCell<Core>>,
    heard: Heard,
    late: LateWaker,
    /// The page and the card's title of each page `walk` arrived on.
    visited: Vec<(Page, String)>,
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
    fixture_with(Options {
        daemon: with_daemon,
        ..Options::default()
    })
}

fn fixture_with(options: Options) -> Fixture {
    let directory = tempfile::tempdir().expect("a directory");
    let socket = directory.path().join("installer.sock");
    let heard = if options.daemon {
        Heard::serve(socket.clone(), options.probing)
    } else {
        Heard::default()
    };
    let late = LateWaker::new();
    let mut rig = Rig::new(&[(OUTPUT, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let config = Config {
        socket: socket.clone(),
        bar_height: 32.0,
        programs: options.programs,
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
        visited: Vec::new(),
        _directory: directory,
    };
    fixture.settle();
    fixture
}

/// The choices a walk to the Summary makes; what is left at its default is what a person who only presses Continue gets.
struct Walk {
    hostname: &'static str,
    disk: &'static str,
    /// After the disk is chosen, on the Disk page.
    disk_page: Vec<Msg>,
    /// On the Partitions page, once it shows its rows.
    partitions: Vec<Msg>,
    /// On the Storage page.
    storage: Vec<Msg>,
    /// On the Account page, after the name and the password.
    account: Vec<Msg>,
}

impl Walk {
    fn new(hostname: &'static str) -> Self {
        Self {
            hostname,
            disk: "/dev/vda",
            disk_page: Vec::new(),
            partitions: Vec::new(),
            storage: Vec::new(),
            account: Vec::new(),
        }
    }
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

    /// Takes turns until `done` holds or six seconds pass.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Core) -> bool) {
        for _ in 0..240 {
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

    fn page(&self) -> Page {
        self.core.borrow().wizard().page
    }

    /// Return on the card, and the wait for `page`, which is noted with its title.
    fn on_to(&mut self, page: Page) {
        self.tap("Return");
        self.until("the page changed", move |core| core.wizard().page == page);
        let title = self.core.borrow().wizard().chrome().title;
        self.visited.push((page, title));
    }

    /// The probe answered.
    fn ready(&mut self) {
        self.until("the probe answered", |core| {
            core.wizard().state.probe_state == ProbeState::Ready
        });
    }

    /// Goes through the pages to the Summary, the way a person does: Return on the card for the pages that only ask to go on, and
    /// the pages' own answers where a choice is needed.
    fn walk(&mut self, walk: Walk) {
        self.ready();
        for page in [
            Page::Keyboard,
            Page::Network,
            Page::Timezone,
            Page::Hostname,
        ] {
            self.on_to(page);
        }
        self.send([Msg::Hostname(walk.hostname.to_owned())]);
        self.on_to(Page::Disk);
        self.send([Msg::ChooseDisk(walk.disk.to_owned())]);
        self.send(walk.disk_page);
        let manual = self.core.borrow().wizard().state.storage == Storage::Manual;
        if manual {
            self.on_to(Page::Partitions);
            self.send(walk.partitions);
        }
        self.on_to(Page::Storage);
        self.send(walk.storage);
        self.on_to(Page::Account);
        self.send(
            [
                Msg::FullName("Alex Morgan".to_owned()),
                Msg::Password("correct horse battery".to_owned()),
                Msg::PasswordConfirm("correct horse battery".to_owned()),
            ]
            .into_iter()
            .chain(walk.account),
        );
        self.on_to(Page::Summary);
    }

    fn walk_to_summary(&mut self, hostname: &'static str) {
        self.walk(Walk::new(hostname));
    }

    /// The yes on the Summary and Return on the card: the install is asked for.
    fn install(&mut self) {
        self.send([Msg::Consent(true)]);
        self.tap("Return");
    }

    fn wizard(&self) -> bingux_shell_installer::wizard::Wizard {
        self.core.borrow().wizard().clone()
    }
}

/// A program that records what it was given: its arguments on one line of `DIR/NAME.args`, and what it read on its standard input
/// in `DIR/NAME.stdin`; it prints what `output` says for a `case` on the arguments.
fn stand_in(directory: &Path, name: &str, output: &str) -> String {
    let path = directory.join(name);
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{dir}/{name}.args'\ncase \"$*\" in\n{output}\nesac\n",
        dir = directory.display()
    );
    std::fs::write(&path, script).expect("a script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    path.to_string_lossy().into_owned()
}

/// A program that only records its arguments.
fn recorder(directory: &Path, name: &str) -> String {
    stand_in(directory, name, "*) ;;")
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

// ---- The pages ----------------------------------------------------------------------------------------------------------------

#[test]
fn every_page_of_the_wizard_is_reached_and_says_its_own_title() {
    let mut fixture = fixture_with(Options {
        probing: Probing::Rich,
        ..Options::default()
    });
    fixture.walk(Walk {
        disk: "/dev/vdb",
        disk_page: vec![Msg::ChooseMode(Storage::Manual)],
        ..Walk::new("bingux-pages")
    });
    let titles: Vec<(Page, &str)> = fixture
        .visited
        .iter()
        .map(|(page, title)| (*page, title.as_str()))
        .collect();
    assert_eq!(
        titles,
        [
            (Page::Keyboard, "Keyboard"),
            (Page::Network, "Network"),
            (Page::Timezone, "Time zone"),
            (Page::Hostname, "Computer name"),
            (Page::Disk, "Disk"),
            (Page::Partitions, "Partitions"),
            (Page::Storage, "Storage"),
            (Page::Account, "Your account"),
            (Page::Summary, "Ready to install"),
        ]
    );
    let card = fixture.card();
    let (metrics, _, _) = place(&output(), 32.0);
    assert_eq!(
        fixture.rig.comp.number(card.0, "width"),
        f64::from(metrics.frame().0),
        "the card keeps its frame on every page"
    );
    assert_eq!(
        fixture.wizard().chrome().primary,
        "Install",
        "a manual layout that formats nothing is a plain Install"
    );
    fixture.install();
    fixture.until("the Finished page", |core| {
        core.wizard().page == Page::Finished
    });
    assert_eq!(fixture.wizard().chrome().title, "Bingux is installed");
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn back_keeps_what_was_chosen_and_the_first_pages_have_no_way_back() {
    let mut fixture = fixture(true);
    fixture.ready();
    assert!(
        !fixture.wizard().chrome().back,
        "Welcome has no Back, as the QML has"
    );
    fixture.send([Msg::Locale(2)]);
    fixture.on_to(Page::Keyboard);
    assert_eq!(
        fixture.wizard().state.keymap,
        "de",
        "a language moves the keyboard"
    );
    fixture.send([Msg::Keymap("fr")]);
    fixture.tap("Escape");
    fixture.until("Welcome", |core| core.wizard().page == Page::Welcome);
    fixture.tap("Escape");
    assert_eq!(
        fixture.page(),
        Page::Welcome,
        "Escape on Welcome goes nowhere"
    );
    fixture.on_to(Page::Keyboard);
    assert_eq!(
        fixture.wizard().state.keymap,
        "fr",
        "the layout picked on the Keyboard page is kept across Back"
    );
    assert_eq!(fixture.wizard().state.locale, "de_DE.UTF-8");
}

// ---- The daemon's calls -------------------------------------------------------------------------------------------------------

#[test]
fn the_disk_page_asks_the_daemon_again_each_time_it_opens() {
    let mut fixture = fixture(true);
    fixture.walk_to_disk();
    let probes = fixture.heard.clone();
    assert_eq!(
        probes.of("probe").len(),
        2,
        "one at the start, one as Disk opened"
    );
    fixture.tap("Escape");
    fixture.until("Hostname", |core| core.wizard().page == Page::Hostname);
    assert_eq!(
        probes.of("probe").len(),
        2,
        "going back to the page before asks nothing"
    );
    fixture.on_to(Page::Disk);
    let again = probes.clone();
    fixture.until("the third probe", move |_| again.of("probe").len() == 3);
    fixture.until("the probe answered", |core| {
        core.wizard().state.probe_state == ProbeState::Ready
    });
}

#[test]
fn a_probe_that_fails_says_why_and_try_again_asks_once_more() {
    let mut fixture = fixture_with(Options {
        probing: Probing::BusyOnce,
        ..Options::default()
    });
    fixture.until("the probe failed", |core| {
        core.wizard().state.probe_state == ProbeState::Failed
    });
    assert_eq!(
        fixture.wizard().state.probe_error,
        "another install is running",
        "the daemon's own words are what the Disk page shows"
    );
    fixture.send([Msg::ProbeAgain]);
    fixture.ready();
    assert_eq!(fixture.heard.of("probe").len(), 2);
    assert_eq!(fixture.wizard().state.probe.disks.len(), 1);
}

impl Fixture {
    /// Through the pages before the Disk page, and on to it.
    fn walk_to_disk(&mut self) {
        self.ready();
        for page in [
            Page::Keyboard,
            Page::Network,
            Page::Timezone,
            Page::Hostname,
            Page::Disk,
        ] {
            self.on_to(page);
        }
        self.until("the probe of the Disk page answered", |core| {
            core.wizard().state.probe_state == ProbeState::Ready
        });
    }
}

/// The plan the daemon hears for the choices of `walk` on a daemon that has `probing`.
fn plan_for(probing: Probing, walk: Walk) -> Value {
    let mut fixture = fixture_with(Options {
        probing,
        ..Options::default()
    });
    fixture.walk(walk);
    fixture.install();
    let heard = fixture.heard.clone();
    fixture.until("the plan reached the daemon", move |_| {
        !heard.of("install").is_empty()
    });
    let plan = fixture.heard.of("install")[0]["plan"].clone();
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
    plan
}

#[test]
fn an_erase_with_every_option_on_reaches_the_daemon_as_one_plan() {
    let plan = plan_for(
        Probing::Rich,
        Walk {
            disk: "/dev/vdb",
            disk_page: vec![Msg::OtherOs(true)],
            storage: vec![
                Msg::Filesystem("btrfs"),
                Msg::Swap("zram"),
                Msg::Encryption(true),
                Msg::Passphrase("a long passphrase".to_owned()),
                Msg::PassphraseConfirm("a long passphrase".to_owned()),
            ],
            account: vec![
                Msg::AutoLogin(true),
                Msg::RootSet(true),
                Msg::RootPassword("root secret 1".to_owned()),
                Msg::RootConfirm("root secret 1".to_owned()),
            ],
            ..Walk::new("all-on")
        },
    );
    assert_eq!(plan["storage"], json!({"mode": "erase"}));
    assert_eq!(plan["disk"], "/dev/vdb");
    assert_eq!(plan["confirm_erase"], "/dev/vdb");
    assert_eq!(plan["other_os"], "allow");
    assert_eq!(plan["filesystem"], "btrfs");
    assert_eq!(plan["swap"], "zram");
    assert!(plan.get("swap_bytes").is_none());
    assert_eq!(
        plan["encryption"],
        json!({"enabled": true, "passphrase": "a long passphrase"})
    );
    assert_eq!(plan["root_password"], "root secret 1");
    let user = &plan["users"][0];
    assert_eq!(plan["autologin"], user["name"]);
    assert_ne!(user["name"], "", "the user name follows the full name");
    assert_eq!(user["admin"], true);
    assert_eq!(plan["firmware"], "auto");
    assert_eq!(plan["timezone"], "Europe/London");
    assert_eq!(plan["locale"], "en_GB.UTF-8");
    assert_eq!(plan["keymap"], "uk");
    assert_eq!(plan["ntp"], true);
}

#[test]
fn free_space_leaves_out_what_only_an_erase_carries() {
    let plan = plan_for(
        Probing::Rich,
        Walk {
            disk: "/dev/vdb",
            disk_page: vec![Msg::ChooseMode(Storage::FreeSpace)],
            ..Walk::new("free-space")
        },
    );
    assert_eq!(plan["storage"], json!({"mode": "free_space"}));
    assert!(plan.get("confirm_erase").is_none() && plan.get("other_os").is_none());
    assert_eq!(plan["swap"], "none");
}

#[test]
fn an_install_alongside_names_the_partition_and_its_new_size() {
    let plan = plan_for(
        Probing::Rich,
        Walk {
            disk: "/dev/vdb",
            disk_page: vec![
                Msg::ChoosePartition("/dev/vdb2".to_owned()),
                Msg::ShrinkBytes((60 * GIB) as f64),
            ],
            storage: vec![Msg::Swap("file"), Msg::SwapGib(8)],
            ..Walk::new("alongside")
        },
    );
    assert_eq!(
        plan["storage"],
        json!({"mode": "alongside", "shrink": {"partition": "/dev/vdb2", "size_bytes": 60 * GIB}})
    );
    assert!(plan.get("confirm_erase").is_none() && plan.get("other_os").is_none());
    assert_eq!(plan["swap"], "file");
    assert_eq!(plan["swap_bytes"], 8 * GIB);
}

#[test]
fn a_manual_layout_is_the_plan_s_partition_list_and_a_swap_row_is_the_swap() {
    let plan = plan_for(
        Probing::Rich,
        Walk {
            disk: "/dev/vdb",
            disk_page: vec![Msg::ChooseMode(Storage::Manual)],
            partitions: vec![Msg::AddRow("swap")],
            ..Walk::new("by-hand")
        },
    );
    assert_eq!(plan["storage"]["mode"], "manual");
    assert_eq!(plan["confirm_erase"], "/dev/vdb");
    let rows = plan["storage"]["partitions"].as_array().expect("rows");
    let roles: Vec<&str> = rows.iter().filter_map(|row| row["role"].as_str()).collect();
    assert_eq!(roles, ["esp", "root", "swap"]);
    assert_eq!(
        rows[0]["action"], "reuse",
        "the EFI partition that is there is reused"
    );
    assert_eq!(rows[0]["device"], "/dev/vdb1");
    assert_eq!(rows[1]["action"], "create");
    assert_eq!(rows[2]["size_bytes"], 4 * GIB);
    assert_eq!(plan["swap"], "partition");
    assert!(
        plan.get("swap_bytes").is_none(),
        "the swap row carries the size"
    );
}

#[test]
fn a_cancel_is_sent_on_a_connection_of_its_own_and_the_daemon_accepts_it_before_the_commit() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("hold");
    fixture.install();
    fixture.until("the install is in its validate phase", |core| {
        core.wizard().page == Page::Progress && core.wizard().cancellable()
    });
    assert!(
        fixture.wizard().chrome().secondary_visible,
        "Cancel shows before the commit"
    );
    fixture.send([Msg::Secondary]);
    let heard = fixture.heard.clone();
    fixture.until("the daemon heard the cancel", move |_| {
        !heard.of("cancel").is_empty()
    });
    assert_eq!(fixture.heard.of("install").len(), 1);
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    let wizard = fixture.wizard();
    assert_eq!(wizard.install.error_code, "cancelled");
    assert_eq!(wizard.disk_untouched(), Some(true));
    assert_eq!(wizard.error_hint(), "Nothing on the disk was changed.");
}

#[test]
fn cancel_is_gone_once_the_commit_phase_is_told() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("commit");
    fixture.install();
    fixture.until("the commit phase", |core| {
        core.wizard().install.phase == "commit"
    });
    fixture.settle();
    let wizard = fixture.wizard();
    assert!(!wizard.cancellable());
    assert!(
        !wizard.chrome().secondary_visible,
        "no Cancel on the card from the commit phase on"
    );
    fixture.send([Msg::Secondary]);
    fixture.settle();
    assert!(
        fixture.heard.of("cancel").is_empty(),
        "a press on nothing sends nothing"
    );
    fixture.heard.release.store(true, Ordering::Release);
    fixture.until("the Finished page", |core| {
        core.wizard().page == Page::Finished
    });
}

#[test]
fn a_cancel_the_daemon_refuses_as_the_commit_begins_is_shown_and_the_install_goes_on() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("late");
    fixture.install();
    fixture.until("the install is cancellable", |core| {
        core.wizard().page == Page::Progress && core.wizard().cancellable()
    });
    fixture.send([Msg::Secondary]);
    fixture.until("the refusal", |core| !core.wizard().cancel_note.is_empty());
    let wizard = fixture.wizard();
    assert!(
        wizard.cancel_note.contains("cancel is refused"),
        "the daemon's own words: {}",
        wizard.cancel_note
    );
    assert!(
        wizard
            .install
            .log
            .iter()
            .any(|line| line.contains("cancel is refused")),
        "the refusal is in the log too"
    );
    assert_eq!(wizard.page, Page::Progress, "the install is still going");
    assert!(!fixture.heard.cancelled.load(Ordering::Acquire));
    fixture.heard.release.store(true, Ordering::Release);
    fixture.until("the Finished page", |core| {
        core.wizard().page == Page::Finished
    });
}

// ---- The failure states -------------------------------------------------------------------------------------------------------

const UNTOUCHED: &str = "Nothing on the disk was changed.";
const PARTLY: &str = "The disk may be partly written. Run the install again to start over.";

#[test]
fn each_error_the_daemon_can_send_ends_on_the_page_that_can_fix_it() {
    // (the computer name that makes the fake daemon fail, the code it sends, the primary button or none, what the page says of
    // the disk).
    let cases = [
        (
            "e-disk-too-small",
            "disk_too_small",
            Some("Choose another disk"),
            UNTOUCHED,
        ),
        (
            "e-disk-is-live-medium",
            "disk_is_live_medium",
            Some("Choose another disk"),
            UNTOUCHED,
        ),
        (
            "e-other-os-present",
            "other_os_present",
            Some("Choose another disk"),
            UNTOUCHED,
        ),
        (
            "e-no-free-space",
            "no_free_space",
            Some("Choose another disk"),
            UNTOUCHED,
        ),
        (
            "e-not-gpt",
            "not_gpt",
            Some("Choose another disk"),
            UNTOUCHED,
        ),
        (
            "e-cannot-shrink",
            "cannot_shrink",
            Some("Choose another disk"),
            UNTOUCHED,
        ),
        (
            "e-invalid-plan",
            "invalid_plan",
            Some("Review settings"),
            UNTOUCHED,
        ),
        (
            "e-unsupported",
            "unsupported",
            Some("Review settings"),
            UNTOUCHED,
        ),
        ("e-missing-tool", "missing_tool", None, UNTOUCHED),
        ("e-busy", "busy", Some("Try again"), UNTOUCHED),
        (
            "p-payload-failed",
            "payload_failed",
            Some("Try again"),
            UNTOUCHED,
        ),
        (
            "w-storage-failed",
            "storage_failed",
            Some("Try again"),
            PARTLY,
        ),
        (
            "w-bootloader-failed",
            "bootloader_failed",
            Some("Try again"),
            PARTLY,
        ),
        (
            "w-cannot-shrink",
            "cannot_shrink",
            Some("Try again"),
            PARTLY,
        ),
    ];
    for (hostname, code, button, hint) in cases {
        let mut fixture = fixture(true);
        fixture.walk_to_summary(hostname);
        fixture.install();
        fixture.until("the Error page", |core| core.wizard().page == Page::Error);
        let wizard = fixture.wizard();
        assert_eq!(wizard.install.error_code, code, "{hostname}");
        assert_eq!(wizard.install.state, InstallState::Failed, "{hostname}");
        assert_eq!(wizard.error_hint(), hint, "{hostname}");
        let chrome = wizard.chrome();
        assert_eq!(chrome.primary_visible, button.is_some(), "{hostname}");
        if let Some(button) = button {
            assert_eq!(chrome.primary, button, "{hostname}");
        }
        assert!(!chrome.title.is_empty(), "{hostname}");
        assert!(
            !wizard.consented(),
            "{hostname}: a failure spends the yes that started the install"
        );
        assert_eq!(fixture.rig.warnings(), Vec::<String>::new(), "{hostname}");
    }
}

#[test]
fn an_error_that_the_disk_caused_leads_back_to_the_disk_and_asks_the_daemon_again() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("e-disk-too-small");
    fixture.install();
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    let before = fixture.heard.of("probe").len();
    fixture.send([Msg::Primary]);
    fixture.until("the Disk page", |core| core.wizard().page == Page::Disk);
    let heard = fixture.heard.clone();
    fixture.until("a fresh probe", move |_| heard.of("probe").len() > before);
}

#[test]
fn a_retry_goes_back_to_the_summary_and_runs_the_plan_only_on_a_new_yes() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("flaky");
    fixture.install();
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    fixture.send([Msg::Primary]);
    fixture.until("the Summary", |core| core.wizard().page == Page::Summary);
    assert_eq!(fixture.heard.of("install").len(), 1);
    assert!(!fixture.wizard().consented());
    fixture.tap("Return");
    fixture.settle();
    assert_eq!(
        fixture.heard.of("install").len(),
        1,
        "Return on the Summary without the yes asks nothing of the daemon"
    );
    fixture.install();
    fixture.until("the Finished page", |core| {
        core.wizard().page == Page::Finished
    });
    let installs = fixture.heard.of("install");
    assert_eq!(installs.len(), 2);
    assert_eq!(
        installs[0]["plan"], installs[1]["plan"],
        "the same plan runs again"
    );
    assert_eq!(
        fixture.wizard().install.error_code,
        "",
        "a new install starts with a clean result"
    );
}

#[test]
fn a_service_that_stops_after_the_partition_phase_says_the_disk_may_be_written() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("drops");
    fixture.install();
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    let wizard = fixture.wizard();
    assert_eq!(wizard.install.error_code, "unavailable");
    assert_eq!(wizard.disk_untouched(), None);
    assert!(
        wizard
            .error_hint()
            .contains("the disk may be partly written"),
        "{}",
        wizard.error_hint()
    );
    assert_eq!(wizard.chrome().primary, "Try again");
    assert!(
        wizard
            .install
            .log
            .iter()
            .any(|line| line.starts_with("Failed (unavailable)")),
        "the log ends with the failure: {:?}",
        wizard.install.log
    );
}

#[test]
fn the_log_of_a_failed_install_can_be_saved_and_the_page_names_the_file() {
    let mut fixture = fixture(true);
    fixture.walk_to_summary("fails");
    fixture.install();
    fixture.until("the Error page", |core| core.wizard().page == Page::Error);
    fixture.send([Msg::SaveLog]);
    fixture.until("the log saved", |core| !core.wizard().saved_path.is_empty());
    let path = fixture.wizard().saved_path;
    let text = std::fs::read_to_string(&path).expect("the log file");
    let _ = std::fs::remove_file(&path);
    assert!(
        text.contains("Failed (storage_failed): mkfs failed"),
        "{text}"
    );
    assert!(text.contains("[copy] 12 files"), "{text}");
    assert!(fixture.wizard().save_error.is_empty());
}

// ---- The programs -------------------------------------------------------------------------------------------------------------

#[test]
fn try_bingux_and_restart_run_the_programs_the_session_names() {
    let directory = tempfile::tempdir().expect("a directory");
    let live = recorder(directory.path(), "live-switch");
    let reboot = recorder(directory.path(), "reboot");
    let mut fixture = fixture_with(Options {
        programs: Programs {
            nmcli: "nmcli".to_owned(),
            live_switch: vec![live, "live".to_owned()],
            reboot: vec![reboot],
        },
        ..Options::default()
    });
    fixture.ready();
    fixture.send([Msg::Secondary]);
    let record = directory.path().join("live-switch.args");
    fixture.until("the live switch ran", |_| record.exists());
    assert_eq!(
        std::fs::read_to_string(&record).expect("args").trim(),
        "live"
    );
    fixture.walk_to_summary("bingux-finish");
    fixture.install();
    fixture.until("the Finished page", |core| {
        core.wizard().page == Page::Finished
    });
    fixture.send([Msg::Primary]);
    let record = directory.path().join("reboot.args");
    fixture.until("the reboot ran", |_| record.exists());
    assert!(
        fixture.wizard().start_error.is_empty(),
        "{}",
        fixture.wizard().start_error
    );
}

#[test]
fn a_program_that_is_not_there_says_so_on_the_page_it_was_asked_from() {
    let mut fixture = fixture_with(Options {
        programs: Programs {
            nmcli: "nmcli".to_owned(),
            live_switch: vec![
                "/nonexistent/bingux-live-switch".to_owned(),
                "live".to_owned(),
            ],
            reboot: vec!["/nonexistent/reboot".to_owned()],
        },
        ..Options::default()
    });
    fixture.ready();
    fixture.send([Msg::Secondary]);
    fixture.until("the failure", |core| !core.wizard().start_error.is_empty());
    assert!(
        fixture
            .wizard()
            .start_error
            .starts_with("The live desktop could not be started"),
        "{}",
        fixture.wizard().start_error
    );
    fixture.on_to(Page::Keyboard);
    assert!(
        fixture.wizard().start_error.is_empty(),
        "what the program said belongs to the page it was started from"
    );
}

#[test]
fn the_network_page_lists_what_nmcli_prints_and_joins_with_the_password_on_stdin() {
    let directory = tempfile::tempdir().expect("a directory");
    let dir = directory.path().display();
    let nmcli = stand_in(
        directory.path(),
        "nmcli",
        &format!(
            "*\"wifi list\"*) printf '*:82:WPA2:HomeNet\\n :64:WPA2:Cafe Guest\\n :23::Open Lobby\\n' ;;\n\
             *connect*) cat >> '{dir}/nmcli.stdin' ;;\n\
             *device) printf 'eth0:ethernet:connected\\n' ;;"
        ),
    );
    let mut fixture = fixture_with(Options {
        programs: Programs {
            nmcli,
            ..Programs::default()
        },
        ..Options::default()
    });
    fixture.ready();
    fixture.on_to(Page::Keyboard);
    fixture.on_to(Page::Network);
    fixture.until("the networks", |core| {
        core.wizard().network.networks.len() == 3
    });
    let wizard = fixture.wizard();
    assert_eq!(wizard.network.wired, "Wired: connected");
    let names: Vec<&str> = wizard
        .network
        .networks
        .iter()
        .map(|n| n.ssid.as_str())
        .collect();
    assert_eq!(
        names,
        ["HomeNet", "Cafe Guest", "Open Lobby"],
        "connected first, then by signal"
    );
    fixture.send([
        Msg::SelectNetwork("Cafe Guest".to_owned()),
        Msg::NetworkPassword("short".to_owned()),
    ]);
    fixture.send([Msg::Join]);
    fixture.settle();
    assert!(
        !directory.path().join("nmcli.stdin").exists(),
        "a password under 8 characters is not sent"
    );
    fixture.send([Msg::NetworkPassword("hunter2hunter2".to_owned())]);
    fixture.send([Msg::Join]);
    let stdin = directory.path().join("nmcli.stdin");
    fixture.until("the join ran", |_| stdin.exists());
    fixture.until("the join ended", |core| !core.wizard().network.busy);
    assert_eq!(
        std::fs::read_to_string(&stdin).expect("stdin"),
        "hunter2hunter2\n"
    );
    let args = std::fs::read_to_string(directory.path().join("nmcli.args")).expect("args");
    assert!(
        args.contains("--ask") && args.contains("connect Cafe Guest"),
        "{args}"
    );
    assert!(
        !args.contains("hunter2"),
        "the password is not on a command line: {args}"
    );
    assert!(
        fixture
            .wizard()
            .network
            .status
            .starts_with("Connected to Cafe Guest"),
        "{}",
        fixture.wizard().network.status
    );
}
