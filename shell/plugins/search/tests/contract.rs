//! Contract tests of the search plugin: its card against Gnoblin's test compositor and a daemon that speaks the real protocol.
//!
//! They assert what pixels cannot show: where the card is for an output's size, that it grows with its rows and takes the
//! keyboard, what a key and a press do to it, that Escape and a press outside close it, and what reaches the daemon. The daemon
//! is a thread on a socket in a temporary directory, so the plugin's own connection code runs unchanged.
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

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::{LateWaker, Nid, OutputInfo, Stage};
use bingux_shell_search::core::{Config, Emit};
use bingux_shell_search::daemon::Daemon;
use bingux_shell_search::layout::Area;
use bingux_shell_search::plugin::{Search, install};
use bingux_shell_search::thumbs::Resolver;
use gnoblin::Val;
use serde_json::{Value, json};
use support::Rig;

const OUTPUT: u64 = 30;

/// What the fake daemon heard, by the line.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<Value>>>);

impl Heard {
    fn lines(&self) -> Vec<Value> {
        self.0.lock().expect("lock").clone()
    }

    fn of(&self, kind: &str) -> Vec<Value> {
        self.lines()
            .into_iter()
            .filter(|line| line["type"] == kind)
            .collect()
    }
}

fn app(id: &str, title: &str, score: f64) -> Value {
    json!({
        "resultId": id, "desktopId": format!("{id}.desktop"), "providerId": "applications", "kind": "application",
        "title": title, "subtitle": "An application", "icon": "application-x-executable", "score": score,
    })
}

fn a_file(id: &str, path: &str, score: f64) -> Value {
    json!({
        "resultId": id, "providerId": "files", "kind": "file",
        "title": path.rsplit('/').next().unwrap_or(path), "subtitle": path, "icon": "", "score": score,
    })
}

/// A daemon on `socket`: `fi` finds three applications, `ph` a picture file, anything else nothing; it answers an activation.
fn serve(socket: PathBuf) -> (Heard, Arc<AtomicBool>) {
    let listener = UnixListener::bind(&socket).expect("a socket");
    let heard = Heard::default();
    let stop = Arc::new(AtomicBool::new(false));
    let (record, halt) = (heard.clone(), Arc::clone(&stop));
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else {
                return;
            };
            let record = record.clone();
            let halt = Arc::clone(&halt);
            thread::spawn(move || {
                let reader = BufReader::new(connection.try_clone().expect("a clone"));
                for line in reader.lines() {
                    let Ok(line) = line else {
                        return;
                    };
                    if halt.load(Ordering::Relaxed) {
                        return;
                    }
                    let Ok(message) = serde_json::from_str::<Value>(&line) else {
                        return;
                    };
                    record.0.lock().expect("lock").push(message.clone());
                    let id = message["requestId"].as_str().unwrap_or("x").to_owned();
                    let reply = match message["type"].as_str() {
                        Some("query") => {
                            let results = match message["query"].as_str() {
                                Some("fi") => vec![
                                    app("files", "Files", 0.95),
                                    app("firefox", "Firefox", 0.9),
                                    app("fonts", "Fonts", 0.8),
                                ],
                                Some("ph") => vec![a_file("photo", "/srv/pictures/photo.png", 0.9)],
                                _ => Vec::new(),
                            };
                            Some(
                                json!({"protocolVersion": 1, "type": "results", "requestId": id,
                                "complete": true, "elapsedUsec": 5, "results": results}),
                            )
                        }
                        Some("activate") => Some(
                            json!({"protocolVersion": 1, "type": "activated", "requestId": id}),
                        ),
                        _ => None,
                    };
                    if let Some(reply) = reply {
                        let _ = writeln!(connection, "{reply}");
                    }
                }
            });
        }
    });
    (heard, stop)
}

/// The events the plugin sent, by name and arguments.
type Sent = Rc<RefCell<Vec<(String, Vec<Val>)>>>;

struct Fixture {
    rig: Rig,
    search: Search,
    heard: Heard,
    sent: Sent,
    _directory: tempfile::TempDir,
}

fn outputs() -> Vec<OutputInfo> {
    vec![OutputInfo {
        id: Nid(OUTPUT),
        connector: "DP-1".to_owned(),
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
        scale: 1.0,
        enabled: true,
        primary: true,
    }]
}

fn fixture(with_daemon: bool) -> Fixture {
    fixture_finding(with_daemon, Arc::new(|_| None))
}

/// A fixture whose thumbnails are what `resolver` says.
fn fixture_finding(with_daemon: bool, resolver: Resolver) -> Fixture {
    let directory = tempfile::tempdir().expect("a directory");
    let socket = directory.path().join("search-v1.sock");
    let heard = if with_daemon {
        serve(socket.clone()).0
    } else {
        Heard::default()
    };
    let late = LateWaker::new();
    let daemon = Daemon::connect(Some(socket.clone()), late.clone());
    let mut rig = Rig::new(&[(OUTPUT, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let config = Config {
        socket: Some(socket),
        ..Config::default()
    };
    let sent = Sent::default();
    let record = Rc::clone(&sent);
    let emit: Emit = Rc::new(move |name, args| record.borrow_mut().push((name.to_owned(), args)));
    let search = install(
        &mut rig.shell,
        config,
        daemon,
        &late,
        Box::new(outputs),
        emit,
        resolver,
    );
    rig.start();
    // The daemon connects on its own thread: let it.
    for _ in 0..40 {
        rig.advance(Duration::from_millis(25));
        thread::sleep(Duration::from_millis(5));
    }
    Fixture {
        rig,
        search,
        heard,
        sent,
        _directory: directory,
    }
}

impl Fixture {
    /// Runs a second of turns, so every move of the card's height has ended.
    fn settle(&mut self) {
        for _ in 0..40 {
            self.rig.advance(Duration::from_millis(25));
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn card(&mut self) -> Nid {
        self.rig.turn();
        self.rig.node("bingux-search#1")
    }

    fn type_text(&mut self, node: Nid, text: &str) {
        for character in text.chars() {
            let key = character.to_string();
            self.rig.comp.key(node.0, &key, &key, true);
            self.rig.comp.key(node.0, &key, &key, false);
            self.rig.advance(Duration::from_millis(20));
        }
    }

    /// Takes turns until `done` holds or three seconds pass.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Rig) -> bool) {
        for _ in 0..120 {
            self.rig.advance(Duration::from_millis(25));
            thread::sleep(Duration::from_millis(10));
            if done(&mut self.rig) {
                return;
            }
        }
        panic!(
            "{what}: heard {:?}; {} popups; warnings {:?}; log {:?}",
            self.heard.lines(),
            self.rig.shell.open_popups().len(),
            self.rig.warnings(),
            self.rig
                .stage()
                .log_lines()
                .iter()
                .rev()
                .take(5)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn the_card_opens_centred_above_the_middle_and_takes_the_keyboard() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    // The daemon's state reaches the card in its first turns; the card follows the message that shows until then.
    fixture.until("the card settled at the field's height", |rig| {
        rig.comp.number(node.0, "height") == 64.0 && rig.comp.number(node.0, "width") == 660.0
    });
    fixture.settle();
    // No dock reports in this session: the QML with `desktop.dock` off, whose `dockSafeInset` is 0 (`shell.qml:209`).
    let area = Area {
        width: 1920.0,
        height: 1080.0,
        bar: 32.0,
        dock: 0.0,
    };
    assert_eq!(fixture.rig.comp.number(node.0, "width"), 660.0);
    assert_eq!(
        fixture.rig.comp.number(node.0, "height"),
        64.0,
        "the field and the card's inset"
    );
    // The card sits in its popup's frame: the frame carries the place, and the card is half the frame's band into it.
    let frame = fixture
        .rig
        .comp
        .parent_of(node.0)
        .expect("the card's frame");
    assert_eq!(
        fixture.rig.comp.number(frame, "x") + fixture.rig.comp.number(node.0, "x"),
        630.0
    );
    assert_eq!(
        fixture.rig.comp.number(frame, "y") + fixture.rig.comp.number(node.0, "y"),
        area.card_top(64.0).round()
    );
    assert_eq!(
        fixture.rig.stage().focus(),
        Some(node),
        "the card has the keyboard"
    );
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

/// Where the card's top is on the output, in the frame's coordinates and the card's own.
fn card_top(fixture: &mut Fixture, node: Nid) -> f64 {
    let frame = fixture
        .rig
        .comp
        .parent_of(node.0)
        .expect("the card's frame");
    fixture.rig.comp.number(frame, "y") + fixture.rig.comp.number(node.0, "y")
}

#[test]
fn an_open_card_follows_the_dock_edge_and_an_update_in_a_borrowed_turn_is_not_lost() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.settle();
    let area = |dock| Area {
        width: 1920.0,
        height: 1080.0,
        bar: 32.0,
        dock,
    };
    assert_eq!(
        card_top(&mut fixture, node),
        area(0.0).card_top(64.0).round()
    );
    // The dock reports a shown edge 120 px up while the card is open: `searchUsableBottom` is a live binding, so the card moves.
    fixture.search.dock_changed(&Edge {
        output: "DP-1".to_owned(),
        top: 120.0,
        visible: true,
    });
    fixture.settle();
    assert_eq!(
        card_top(&mut fixture, node),
        area(120.0).card_top(64.0).round()
    );
    // The dock goes at a moment the core is borrowed (the update arrives in the middle of one of its turns): it is kept, and the
    // card is laid out for it at the next turn.
    {
        let _turn = fixture.search.core().borrow_mut();
        fixture.search.dock_changed(&Edge::absent());
    }
    fixture.settle();
    assert_eq!(
        card_top(&mut fixture, node),
        area(0.0).card_top(64.0).round()
    );
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn typing_sends_a_query_and_the_card_grows_with_its_rows() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.type_text(node, "fi");
    fixture.until("the query reached the daemon", |_| true);
    let heard = fixture.heard.clone();
    fixture.until("the daemon heard the query", move |_| {
        heard.of("query").iter().any(|line| line["query"] == "fi")
    });
    // 6 + 52 + 4 + (24 + 50 + 2 + 50 + 2 + 50) + 6
    fixture.until("the card grew to its three rows", move |rig| {
        rig.comp.number(node.0, "height") >= 246.0
    });
    assert_eq!(fixture.rig.comp.number(node.0, "height"), 246.0);
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn return_activates_the_selected_row_and_the_card_goes_when_the_daemon_says_it_opened() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.type_text(node, "fi");
    fixture.until("rows", move |rig| {
        rig.comp.number(node.0, "height") >= 246.0
    });
    fixture.rig.comp.key(node.0, "Down", "", true);
    fixture.rig.comp.key(node.0, "Down", "", false);
    fixture.rig.advance(Duration::from_millis(30));
    fixture.rig.comp.key(node.0, "Return", "", true);
    fixture.rig.comp.key(node.0, "Return", "", false);
    let heard = fixture.heard.clone();
    fixture.until("the activation reached the daemon", move |_| {
        !heard.of("activate").is_empty()
    });
    assert_eq!(
        fixture.heard.of("activate")[0]["resultId"],
        "firefox",
        "the second row"
    );
    fixture.until("the card closed", |rig| rig.shell.open_popups().is_empty());
}

#[test]
fn escape_closes_the_card_and_gives_the_keyboard_back() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.rig.comp.key(node.0, "Escape", "", true);
    fixture.rig.comp.key(node.0, "Escape", "", false);
    fixture.until("the card closed", |rig| rig.shell.open_popups().is_empty());
    assert_ne!(fixture.rig.stage().focus(), Some(node));
}

#[test]
fn a_press_outside_the_card_closes_it() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    fixture.card();
    let catcher = fixture.rig.node("bingux-popups-catcher DP-1");
    fixture
        .rig
        .comp
        .pointer(catcher.0, "release", 10.0, 10.0, 0x110);
    fixture.until("the card closed", |rig| rig.shell.open_popups().is_empty());
}

#[test]
fn the_bars_request_toggles_and_another_panel_closes_it() {
    let mut fixture = fixture(true);
    fixture.search.requested("toggle", Some("DP-1"));
    fixture.card();
    assert_eq!(fixture.rig.shell.open_popups().len(), 1);
    fixture.search.other_opened();
    fixture.until("the card closed", |rig| rig.shell.open_popups().is_empty());
    fixture.search.requested("open", None);
    fixture.card();
    fixture.search.requested("toggle", None);
    fixture.until("the card closed", |rig| rig.shell.open_popups().is_empty());
}

#[test]
fn a_daemon_that_is_not_there_gives_the_card_its_message_under_the_field() {
    let mut fixture = fixture(false);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.type_text(node, "a");
    // 6 + 52 + 4 + the message (24 + 15.73 + 4 + 14.52) + 6, rounded.
    fixture.until("the message made room", move |rig| {
        rig.comp.number(node.0, "height") == 126.0
    });
    assert_eq!(fixture.rig.comp.number(node.0, "height"), 126.0);
}

#[test]
fn a_card_that_is_idle_writes_no_pixels() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.rig.advance(Duration::from_millis(100));
    let before = fixture.rig.stage().picture_writes(node);
    for _ in 0..10 {
        fixture.rig.advance(Duration::from_millis(100));
    }
    // The focused field's caret blinks on the real clock (`use_cursor_blink`: 500 ms after the last key, then a 100 ms fade and a
    // 750 ms wait), which a loaded machine reaches while the rig's clock runs its second. Idle is that and no more: the writes
    // repaint at most the 64 px tile the caret is in, never the card.
    let damage = fixture.rig.stage().picture_damage(node);
    for (turn, rects) in damage.iter().enumerate().skip(before) {
        assert!(
            !rects.is_empty()
                && rects
                    .iter()
                    .all(|[_, _, width, height]| *width <= 64 && *height <= 64),
            "an idle card repainted more than the caret's tile: write {turn} damaged {rects:?}"
        );
    }
}

/// Presses and releases a key on the card's node.
fn tap(fixture: &mut Fixture, node: Nid, key: &str) {
    fixture.rig.comp.key(node.0, key, "", true);
    fixture.rig.comp.key(node.0, key, "", false);
    fixture.rig.advance(Duration::from_millis(30));
}

/// The card with the rows of `fi` on it and the first one selected.
fn card_with_applications(fixture: &mut Fixture) -> Nid {
    fixture.search.open(None);
    let node = fixture.card();
    fixture.type_text(node, "fi");
    fixture.until("the rows", move |rig| {
        rig.comp.number(node.0, "height") >= 246.0
    });
    node
}

fn pins(fixture: &Fixture) -> Vec<(String, bool)> {
    fixture
        .sent
        .borrow()
        .iter()
        .filter(|(name, _)| name == "bingux.dock.pin")
        .filter_map(|(_, args)| match args.as_slice() {
            [Val::Text(id), Val::Bool(pinned)] => Some((id.clone(), *pinned)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_menu_key_opens_the_application_menu_and_pin_to_dock_asks_the_dock() {
    let mut fixture = fixture(true);
    let node = card_with_applications(&mut fixture);
    tap(&mut fixture, node, "Menu");
    fixture.until("the menu opened beside the card", |rig| {
        rig.shell.open_popups().len() == 2
    });
    // Down lights "Open", the next "Pin to dock" (nothing is pinned on a fresh configuration), Return takes it.
    tap(&mut fixture, node, "Down");
    tap(&mut fixture, node, "Down");
    tap(&mut fixture, node, "Return");
    let sent = Rc::clone(&fixture.sent);
    fixture.until("the dock was asked", move |_| {
        sent.borrow()
            .iter()
            .any(|(name, _)| name == "bingux.dock.pin")
    });
    assert_eq!(
        pins(&fixture),
        vec![("files.desktop".to_owned(), true)],
        "the first row's application, to be pinned"
    );
    fixture.until("the menu closed and the card stayed", |rig| {
        rig.shell.open_popups().len() == 1
    });
    assert!(
        fixture.heard.of("activate").is_empty(),
        "choosing a pin does not open the application"
    );
}

#[test]
fn open_in_the_application_menu_activates_the_row_and_escape_closes_the_menu_only() {
    let mut fixture = fixture(true);
    let node = card_with_applications(&mut fixture);
    tap(&mut fixture, node, "Menu");
    fixture.until("the menu opened", |rig| rig.shell.open_popups().len() == 2);
    tap(&mut fixture, node, "Escape");
    fixture.until("the menu closed", |rig| rig.shell.open_popups().len() == 1);
    fixture.settle();
    assert_eq!(
        fixture.rig.shell.open_popups().len(),
        1,
        "Escape did not take the card with it"
    );
    tap(&mut fixture, node, "Menu");
    fixture.until("the menu opened again", |rig| {
        rig.shell.open_popups().len() == 2
    });
    tap(&mut fixture, node, "Down");
    tap(&mut fixture, node, "Return");
    let heard = fixture.heard.clone();
    fixture.until("the application was asked for", move |_| {
        !heard.of("activate").is_empty()
    });
    assert_eq!(fixture.heard.of("activate")[0]["resultId"], "files");
}

#[test]
fn a_file_row_asks_for_its_picture_once_and_the_card_repaints_when_it_arrives() {
    let asked = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let released = Arc::new(AtomicBool::new(false));
    let (record, gate) = (Arc::clone(&asked), Arc::clone(&released));
    let resolver: Resolver = Arc::new(move |path| {
        record.lock().expect("lock").push(path.to_path_buf());
        // The picture is made on the thumbnailer's own time: hold it back until the test has looked at the card without it.
        for _ in 0..1000 {
            if gate.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        Some(path.to_path_buf())
    });
    let mut fixture = fixture_finding(true, resolver);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.type_text(node, "ph");
    // 6 + 52 + 4 + (24 + 50) + 6
    fixture.until("the file row", move |rig| {
        rig.comp.number(node.0, "height") >= 142.0
    });
    fixture.settle();
    let before = fixture.rig.stage().picture_writes(node);
    assert_eq!(
        asked.lock().expect("lock").clone(),
        vec![PathBuf::from("/srv/pictures/photo.png")],
        "the row asked for the file's picture, once"
    );
    released.store(true, Ordering::SeqCst);
    fixture.until("the card repainted with the picture", move |rig| {
        rig.stage().picture_writes(node) > before
    });
    fixture.settle();
    assert_eq!(
        asked.lock().expect("lock").len(),
        1,
        "a settled file is not asked for again"
    );
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn right_at_the_end_of_a_file_opens_the_preview_beside_the_card_and_left_closes_it() {
    let mut fixture = fixture(true);
    fixture.search.open(None);
    let node = fixture.card();
    fixture.type_text(node, "ph");
    fixture.until("the file row", move |rig| {
        rig.comp.number(node.0, "height") >= 142.0
    });
    fixture.settle();
    tap(&mut fixture, node, "Right");
    fixture.until("the preview opened beside the card", |rig| {
        rig.shell.open_popups().len() == 2
    });
    fixture.settle();
    tap(&mut fixture, node, "Left");
    fixture.until("the preview closed and the card stayed", |rig| {
        rig.shell.open_popups().len() == 1
    });
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

// ---- keys typed before the card has the keyboard ---------------------------------------------------------------------------

const SUPER_L: u32 = 0xffeb;

/// A key event as the compositor's input filter is given it.
fn raw_key(
    code: u32,
    keysym: u32,
    pressed: bool,
    at_ms: u64,
) -> gnoblin::hooks::InputEvent<'static> {
    let mut event = gnoblin::hooks::InputEvent::key(code, pressed);
    event.keysym = keysym;
    event.time_us = at_ms * 1000;
    event
}

/// What the input filter does with `event`, as the plugin's filter asks the held keys: a tap of Super is `tapped`.
fn filtered(
    fixture: &Fixture,
    event: &gnoblin::hooks::InputEvent<'_>,
    tapped: bool,
) -> gnoblin::hooks::Verdict {
    let early = Arc::clone(&fixture.search.core().borrow().early);
    early.read(event, tapped)
}

/// The text of the card's field.
fn field(fixture: &Fixture) -> String {
    fixture.search.core().borrow().query().to_owned()
}

#[test]
fn keys_typed_after_the_tap_and_before_the_keyboard_are_typed_into_the_card_in_order_and_never_reach_the_window()
 {
    use gnoblin::hooks::Verdict;
    let mut fixture = fixture(true);
    // The tap: Super down and up, the second ends it. The filter holds from here, before the plugin's thread has opened the card.
    assert_eq!(
        filtered(&fixture, &raw_key(125, SUPER_L, true, 0), false),
        Verdict::Pass
    );
    assert_eq!(
        filtered(&fixture, &raw_key(125, SUPER_L, false, 60), true),
        Verdict::Pass
    );
    // Overlapping keys, as fingers make them: f down, i down, f up, r down, i up, r up (evdev codes 33, 23, 19).
    let typing = [
        (33, 0x66, true),
        (23, 0x69, true),
        (33, 0x66, false),
        (19, 0x72, true),
        (23, 0x69, false),
        (19, 0x72, false),
    ];
    for (at, (code, keysym, pressed)) in typing.into_iter().enumerate() {
        assert_eq!(
            filtered(
                &fixture,
                &raw_key(code, keysym, pressed, 100 + at as u64),
                false
            ),
            Verdict::Drop,
            "key {code} ({pressed}) is the card's: the window hears nothing of it"
        );
    }
    // The plugin's thread opens the card the tap asked for; the compositor gives it the keyboard some turns later.
    fixture.search.open(None);
    let node = fixture.card();
    let core = Rc::clone(fixture.search.core());
    fixture.until("the card to type what was held", move |_| {
        core.borrow().query() == "fir"
    });
    assert_eq!(field(&fixture), "fir", "no key lost, doubled or reordered");
    assert_eq!(
        fixture.rig.stage().focus(),
        Some(node),
        "the card has the keyboard"
    );
    // From now on the compositor sends keys to the card itself, and the filter lets them go to it.
    assert_eq!(
        filtered(&fixture, &raw_key(45, 0x78, true, 400), false),
        Verdict::Pass
    );
    fixture.rig.comp.key(node.0, "x", "x", true);
    fixture.rig.comp.key(node.0, "x", "x", false);
    let core = Rc::clone(fixture.search.core());
    fixture.until("the later key to follow the held ones", move |_| {
        core.borrow().query() == "firx"
    });
    assert_eq!(field(&fixture), "firx");
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}
