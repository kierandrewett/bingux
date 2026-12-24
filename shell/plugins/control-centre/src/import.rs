//! The one-time import of the desktop layout, and the snapshot it is made of (`shell.qml:47-66`, `:436-437`).
//!
//! A person whose layout the Quickshell shell saved in its own files (the dock's pins in `gnoblin/dock.ini`, the optional tiles,
//! the sidebar's edge, the bar's order) has none of it in `bingux.toml`. Once, when `layout_version` is not 1 or `control_layout`
//! is missing, the plugin that owns `control_layout` hands the layout the session runs with to `bingux_config::import_layout`
//! (what `bingux-config import-layout` does), which writes it and keeps a backup of what was there. Control Centre owns it
//! because it is the plugin that writes `control_layout` and the optional tiles, and because it is loaded with the rest of the
//! shell: the dock answers `dock::layout` and the sidebar `sidebar::status` for their parts, as the QML asked its objects.
//!
//! The snapshot is the QML's, camel-cased: `version`, `layout`, `desktop`, `dock`, `controlCentre`, `controlLayout`, `sidebar` and
//! `controlCentreReady`. It is also what `controls::layout-snapshot` answers (`binguxctl ipc shell layoutSnapshot`).
//!
//! The import waits, as the QML's timer did, for the dock to have made its first tiles: until then the dock's pins are not the
//! layout a person has. A session without a dock never imports. `BINGUX_LAYOUT_IMPORT=0` turns the import off.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bingux_config::Loaded;
use bingux_config::schema::Desktop;
use bingux_shell_host::Say;
use gnoblin::{Host, LogLevel};
use serde_json::{Map, Value, json};

use crate::model::Shown;

/// How long the import waits between looks at the conditions (`shell.qml:62`, `interval: 200`).
const STEP_MS: u32 = 200;
/// How many looks the import gives the sidebar to answer, once the dock has: a session without the sidebar plugin imports without
/// an edge after this long (5 s).
const SIDEBAR_LOOKS: u32 = 25;
/// While the preferences cannot be read the import looks again this often, in steps of [`STEP_MS`].
const UNREADABLE_BACKOFF: u32 = 10;

/// The bar's right zone in the order the QML draws it before anyone moves a control (`DesktopLayout.js:120-128`).
const BAR_RIGHT: [&str; 8] = [
    "capture",
    "tray",
    "privacy",
    "metrics",
    "keyboard",
    "overflow",
    "controls",
    "notifications",
];
/// The sidebar's panels when the layout names none.
const SIDEBAR_PANELS: [&str; 6] = ["terminal", "notes", "monitor", "calendar", "media", "tasks"];

/// Whether `bingux.toml` still lacks the layout: `layout_version` is not 1, or there is no `control_layout`
/// (`shell.qml:63`).
pub fn needed(desktop: &Desktop) -> bool {
    desktop.layout_version != 1 || desktop.control_layout.is_none()
}

/// The bar's saved order of controls, the `order` of `bingux/top-bar.ini` in the configuration directory (`shell.qml:861-865`).
pub fn bar_order_path() -> PathBuf {
    bingux_config::config_dir().join("top-bar.ini")
}

/// The `order` key of a Qt settings file's `[General]` section: the controls' names joined by commas, quoted when Qt wrote them
/// so. An absent key is empty.
pub fn bar_order(ini: &str) -> String {
    let mut general = true;
    for line in ini.lines() {
        let line = line.trim();
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            general = section == "General";
        } else if general && let Some(value) = line.strip_prefix("order=") {
            return value.trim().trim_matches('"').to_owned();
        }
    }
    String::new()
}

/// The bar's right zone, in the order a person left it: the names of `order` that are controls of the zone, then the rest in the
/// default order (`orderedControls`, `shell.qml:866-875`, less the controls the plugin session does not draw).
fn bar_right(order: &str) -> Vec<&'static str> {
    let mut ordered: Vec<&'static str> = Vec::new();
    for name in order.split(',') {
        if let Some(control) = BAR_RIGHT.iter().find(|control| **control == name.trim())
            && !ordered.contains(control)
        {
            ordered.push(control);
        }
    }
    for control in BAR_RIGHT {
        if !ordered.contains(&control) {
            ordered.push(control);
        }
    }
    ordered
}

/// `topBar.snapshotLayout` (`shell.qml:704-710`): the layout a person saved, else the default one with the right zone in the
/// saved order and the sidebar's panels.
pub fn bar_layout(custom: Option<&BTreeMap<String, Vec<String>>>, order: &str) -> Value {
    if let Some(custom) = custom {
        return json!(custom);
    }
    json!({
        "top-left": ["search"],
        "top-center": ["clock"],
        "top-right": bar_right(order),
        "dock": [],
        "sidebar": SIDEBAR_PANELS,
    })
}

/// The Control Centre's optional tiles as the snapshot names them.
fn controls(shown: Shown) -> Value {
    json!({
        "vpn": shown.vpn,
        "dnd": shown.dnd,
        "nightLight": shown.night_light,
        "power": shown.power,
        "awake": shown.awake,
    })
}

/// What the other plugins answered for their parts: the dock's `dock::layout` and the sidebar's `sidebar::status`, `Null` for a
/// plugin that is not there.
#[derive(Clone, Debug, Default)]
pub struct Parts {
    pub dock: Value,
    pub sidebar: Value,
}

/// The layout snapshot (`layoutSnapshot`, `shell.qml:47-60`).
pub fn snapshot(loaded: &Loaded, shown: Shown, order: &str, parts: &Parts) -> Value {
    let desktop = bingux_config::legacy_json(loaded)["desktop"].clone();
    let dock = &parts.dock;
    let sidebar = &parts.sidebar;
    let mut snapshot = Map::new();
    snapshot.insert("version".into(), json!(1));
    snapshot.insert(
        "layout".into(),
        bar_layout(loaded.config.desktop.layout.as_ref(), order),
    );
    snapshot.insert(
        "dock".into(),
        json!({
            "pinnedApps": dock.get("pinnedApps").cloned().unwrap_or_else(|| json!([])),
            "order": dock.get("order").cloned().unwrap_or_else(|| json!([])),
            "applications": dock.get("applications").cloned().unwrap_or_else(|| json!([])),
        }),
    );
    // `DesktopEditing.desktop.controlCentre || controls`: a saved choice wins over the one the plugin's own state keeps.
    let chosen = if desktop["controlCentre"].is_null() {
        controls(shown)
    } else {
        desktop["controlCentre"].clone()
    };
    snapshot.insert("controlCentre".into(), chosen);
    // The QML shows the saved grouping, else its defaults; the importer's defaults are the same grouping, so the key is left out
    // when nothing is saved.
    if !desktop["controlLayout"].is_null() {
        snapshot.insert("controlLayout".into(), desktop["controlLayout"].clone());
    }
    snapshot.insert("desktop".into(), desktop);
    snapshot.insert(
        "sidebar".into(),
        json!({
            "edge": sidebar.get("edge").cloned().unwrap_or(Value::Null),
            "opened": sidebar.get("open").cloned().unwrap_or(json!(false)),
            "contentType": sidebar.get("contentType").cloned().unwrap_or(json!("")),
        }),
    );
    snapshot.insert("controlCentreReady".into(), json!(true));
    Value::Object(snapshot)
}

/// What the other plugins answered, and whether it is enough to import on.
#[derive(Clone, Debug, Default)]
pub struct Gathered {
    pub parts: Parts,
    /// The dock has made its first tiles.
    pub dock_ready: bool,
    /// The sidebar answered with its edge.
    pub sidebar_there: bool,
}

/// Asks the dock and the sidebar for their parts of the snapshot.
pub fn gather(host: &Host) -> Gathered {
    let ask = |name: &str| {
        host.call_export(name, &[])
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .filter(Value::is_object)
    };
    let dock = ask("dock::layout");
    let sidebar = ask("sidebar::status");
    Gathered {
        dock_ready: dock
            .as_ref()
            .is_some_and(|dock| dock["ready"].as_bool() == Some(true)),
        sidebar_there: sidebar
            .as_ref()
            .is_some_and(|sidebar| sidebar.get("edge").is_some()),
        parts: Parts {
            dock: dock.unwrap_or(Value::Null),
            sidebar: sidebar.unwrap_or(Value::Null),
        },
    }
}

/// The snapshot of the running session, for `controls::layout-snapshot`.
///
/// # Errors
///
/// `bingux.toml` cannot be read.
pub fn running_snapshot(host: &Host, state_dir: &Path) -> Result<Value, String> {
    let loaded = bingux_config::load().map_err(|error| error.to_string())?;
    Ok(snapshot(
        &loaded,
        crate::prefs::load(state_dir).shown,
        &saved_bar_order(),
        &gather(host).parts,
    ))
}

fn saved_bar_order() -> String {
    std::fs::read_to_string(bar_order_path())
        .map(|text| bar_order(&text))
        .unwrap_or_default()
}

/// Writes the layout of `snapshot` into `bingux.toml` unless it is there already: `bingux-config import-layout`.
///
/// # Errors
///
/// The preferences cannot be read or written, or the snapshot is not ready.
pub fn write(snapshot: &Value) -> Result<(), String> {
    bingux_config::import_layout(snapshot)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Where the import is.
enum Phase {
    /// Looking at the conditions every [`STEP_MS`]: `looks` made so far, `rest` of them to leave out (the preferences were
    /// unreadable), and whether the unreadable file was said.
    Looking {
        looks: u32,
        rest: u32,
        said_unreadable: bool,
    },
    /// The worker that writes the layout, and the answer it will send.
    Writing(Receiver<Result<(), String>>),
}

/// Runs the import: one look every [`STEP_MS`] until the layout is imported or does not need to be.
pub struct Importer {
    host: Host,
    state_dir: PathBuf,
    phase: RefCell<Phase>,
}

/// Starts the import on `host`. `BINGUX_LAYOUT_IMPORT=0` starts nothing.
pub fn start(host: &Host, state_dir: PathBuf) {
    if std::env::var("BINGUX_LAYOUT_IMPORT").is_ok_and(|value| value == "0") {
        return;
    }
    let importer = Rc::new(Importer {
        host: host.clone(),
        state_dir,
        phase: RefCell::new(Phase::Looking {
            looks: 0,
            rest: 0,
            said_unreadable: false,
        }),
    });
    importer.schedule();
}

impl Importer {
    fn schedule(self: &Rc<Self>) {
        let me = Rc::clone(self);
        if let Err(error) = self.host.after(STEP_MS, move |_| {
            if me.step() {
                me.schedule();
            }
        }) {
            self.host.say(
                LogLevel::Warn,
                &format!("control-centre: the layout import cannot start: {error}"),
            );
        }
    }

    fn say(&self, level: LogLevel, text: &str) {
        self.host.say(level, &format!("control-centre: {text}"));
    }

    /// One look. True when there is another to make.
    fn step(&self) -> bool {
        let mut phase = self.phase.borrow_mut();
        let (looks, rest, said_unreadable) = match &mut *phase {
            Phase::Writing(worker) => {
                return match worker.try_recv() {
                    Err(TryRecvError::Empty) => true,
                    Ok(Ok(())) => {
                        self.say(
                            LogLevel::Info,
                            "the desktop layout was imported into bingux.toml",
                        );
                        false
                    }
                    Ok(Err(error)) => {
                        self.say(
                            LogLevel::Warn,
                            &format!("the desktop layout was not imported: {error}"),
                        );
                        false
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.say(
                            LogLevel::Warn,
                            "the layout import stopped without an answer",
                        );
                        false
                    }
                };
            }
            Phase::Looking {
                looks,
                rest,
                said_unreadable,
            } => {
                if *rest > 0 {
                    *rest -= 1;
                    return true;
                }
                *looks += 1;
                (*looks, rest, said_unreadable)
            }
        };
        let loaded = match bingux_config::load() {
            Ok(loaded) => loaded,
            Err(error) => {
                if !std::mem::replace(said_unreadable, true) {
                    self.say(
                        LogLevel::Warn,
                        &format!("the layout import waits for bingux.toml to be readable: {error}"),
                    );
                }
                *rest = UNREADABLE_BACKOFF;
                return true;
            }
        };
        if !needed(&loaded.config.desktop) {
            return false;
        }
        let gathered = gather(&self.host);
        if !gathered.dock_ready || (!gathered.sidebar_there && looks < SIDEBAR_LOOKS) {
            // A session whose dock never comes is looked at less often once the sidebar has had its time.
            if looks >= SIDEBAR_LOOKS {
                *rest = UNREADABLE_BACKOFF;
            }
            return true;
        }
        let snapshot = snapshot(
            &loaded,
            crate::prefs::load(&self.state_dir).shown,
            &saved_bar_order(),
            &gathered.parts,
        );
        // The write takes the preferences' lock and a file's time: it is not done on the plugin's thread.
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(write(&snapshot));
        });
        *phase = Phase::Writing(receiver);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_s_order_is_read_from_the_general_section_with_or_without_quotes() {
        assert_eq!(bar_order("[General]\norder=tray,capture\n"), "tray,capture");
        assert_eq!(
            bar_order("[General]\norder=\"tray,capture\"\n"),
            "tray,capture"
        );
        assert_eq!(bar_order("[Other]\norder=tray\n"), "");
        assert_eq!(bar_order(""), "");
    }

    #[test]
    fn a_saved_order_comes_first_unknown_names_are_dropped_and_the_rest_follow() {
        assert_eq!(
            bar_right("controls, bogus,search,tray,controls"),
            [
                "controls",
                "tray",
                "capture",
                "privacy",
                "metrics",
                "keyboard",
                "overflow",
                "notifications"
            ]
        );
        assert_eq!(bar_right(""), BAR_RIGHT);
    }

    #[test]
    fn a_layout_a_person_saved_is_the_bar_s_layout() {
        let custom: BTreeMap<String, Vec<String>> =
            [("top-left".to_owned(), vec!["clock".to_owned()])].into();
        assert_eq!(
            bar_layout(Some(&custom), "tray"),
            json!({"top-left": ["clock"]})
        );
        let default = bar_layout(None, "");
        assert_eq!(default["top-left"], json!(["search"]));
        assert_eq!(default["top-center"], json!(["clock"]));
        assert_eq!(default["sidebar"], json!(SIDEBAR_PANELS));
    }

    #[test]
    fn only_a_file_without_the_layout_needs_the_import() {
        let mut desktop = Desktop::default();
        assert!(needed(&desktop));
        desktop.layout_version = 1;
        assert!(needed(&desktop), "no control groups yet");
        desktop.control_layout = Some(bingux_config::schema::ControlLayout::default());
        assert!(!needed(&desktop));
    }
}
