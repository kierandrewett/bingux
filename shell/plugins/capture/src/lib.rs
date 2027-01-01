//! `capture`: the screenshot and recording tool of the Bingux shell, as a native Gnoblin plugin (`design/surfaces/capture.md`).
//!
//! ```kdl
//! bingux-capture {
//!     path "/path/to/libbingux_shell_capture.so"
//!     prefix "/usr"
//! }
//! ```
//!
//! The block is `bingux-capture` (`capture` is Gnoblin's own section). `path` loads the plugin; `prefix` says where the worker is
//! installed (below). `Alt+S` opens the selector over every output and the toolbar on the first, and closes it again. The
//! toolbar chooses the target (a region, a screen, a window), the mode (a screenshot or a recording), the pointer in the picture and
//! the settings page; the region is drawn, moved and resized with the pointer on the selector and nudged with the arrow keys (10 px
//! with Shift); Tab chooses a window with the window target; Escape goes back from the settings and then closes.
//!
//! The preferences are the `[capture]` section of `$BINGUX_CAPTURE_SETTINGS_PATH`, else `$XDG_CONFIG_HOME/bingux/capture.ini`.
//!
//! | Name                         | Kind      | What                                                                                       |
//! | ---------------------------- | --------- | ------------------------------------------------------------------------------------------ |
//! | `capture::open`              | export    | opens the selector if it is closed; answers the status                                      |
//! | `capture::open_options`      | export    | opens it with the settings page up                                                          |
//! | `capture::close`             | export    | closes it                                                                                   |
//! | `capture::status`            | export    | JSON: `opened`, `state`, `optionsOpen`, `ready`, `kind`, `target`, `screen`, `region`, `message`, `countdown`, `started`, `saved` |
//! | `capture::request_interactive` / `request_desktop` / `request_result` / `request_cancel` | export | the portal backend's screenshot requests: an ID in, JSON out (`design/surfaces/capture.md`) |
//! | `capture::take`              | export    | presses the shutter of an open, ready selector; answers `{"ok":true}` or `{"ok":false,"error"}` |
//! | `capture::stop`              | export    | finishes a recording (or cancels a countdown); takes the time the pointer came onto the stop control, in ms, or nothing |
//! | `capture::options`           | export    | JSON: the twelve preferences                                                                |
//! | `capture::configure`         | export    | takes JSON text of preferences and a `region`; checked whole, then applied; answers the status or `{"error"}` |
//! | `capture::show`              | export    | takes a `kind` and a `target`, and opens                                                    |
//! | `bingux.capture.take`        | event out | a capture was asked for: the request as JSON (never, while `ready` is false)                |
//! | `bingux.capture.state`       | event out | the capture's phase changed: the status as JSON (`state` is `countdown`, `starting`, `recording`, `finalizing`, `saved`, `error`, `idle`) |
//! | `bingux.panel.opened/closed` | event out | `"capture"` when the selector came or went                                                  |
//! | `bingux.panel.opened`        | event in  | another panel opened, so the selector closes                                                |
//!
//! # The worker
//!
//! A plugin is a library in the compositor's process and cannot be a Wayland client of its own compositor, and encoding a picture or
//! a video must not run on the thread that draws the desktop. So the plugin starts `bingux-shell-client` for each job
//! (`capabilities`, `preview`, `capture`, `choose-folder`), which captures over `ext-image-copy-capture-v1`, saves, copies to the
//! clipboard and announces the result; the plugin reads what it says (`worker.rs`, `client.rs`). The program is found by
//! `BINGUX_SHELL_CLIENT`, else `<prefix>/libexec/bingux/bingux-shell-client` (the block's `prefix`), else on `PATH`.
//! `design/surfaces/capture.md` says what each part does.

pub mod client;
pub mod follow;
pub mod layout;
pub mod options;
pub mod region;
pub mod state;
pub mod store;
pub mod surface;
pub mod tip;
pub mod tool;
pub mod worker;

use std::rc::Rc;

use bingux_shell_host::Say;
use bingux_shell_host::panels;
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::options::Options;
use crate::region::Region;
use crate::store::Store;
use crate::surface::{Core, Outside};
use crate::tool::{TakeRequest, Tool, Window};
use crate::worker::Worker;

/// The chord that opens the selector and closes it again.
const KEY: &str = "Alt+s";

fn arg_text(args: &[Val], at: usize) -> String {
    match args.get(at) {
        Some(Val::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

/// What the tool tells the rest of the shell and the log.
struct Events {
    host: gnoblin::Host,
}

impl Outside for Events {
    fn panel(&self, open: bool) {
        if open {
            panels::opened(&self.host, "capture");
        } else {
            panels::closed(&self.host, "capture");
        }
    }

    fn take(&self, request: &TakeRequest) {
        let region = request
            .region
            .map(|r| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height}));
        let body = serde_json::json!({
            "kind": request.options.get("kind"),
            "target": request.options.get("target"),
            "screen": request.screen,
            "region": region,
            "window": request.window,
        })
        .to_string();
        if let Err(error) = self
            .host
            .emit_event("bingux.capture.take", &[Val::Text(body)])
        {
            self.warn(&format!(
                "capture: the request could not be announced: {error}"
            ));
        }
    }

    fn phase(&self, status: &str) {
        if let Err(error) = self
            .host
            .emit_event("bingux.capture.state", &[Val::Text(status.to_owned())])
        {
            self.warn(&format!(
                "capture: the phase could not be announced: {error}"
            ));
        }
    }

    fn warn(&self, text: &str) {
        self.host.say(LogLevel::Warn, text);
    }
}

/// The windows the window target lists, the topmost first: the order the hover pick walks to find the window under the pointer.
/// The compositor paints the tree depth first, "children after their parent, each sibling after the one below it", and a window
/// that no plugin has parented yet is above all of them, so the order is the walk of the tree from the root (the windows in it,
/// back to front), then the windows it did not reach by node id, the whole list turned round ([`tree_order`]). The focus history
/// (the one with the keyboard first) only settles windows the tree does not place. A window with no identifier on the toplevel
/// list yet is listed all the same, with an empty one: it hides the windows under it from the pick, and it cannot be chosen
/// (`Window::pickable`).
fn windows(g: &Gnoblin) -> Vec<Window> {
    use gnoblin::stdlib::prelude::*;

    let listed = || -> gnoblin::Result<Vec<Client>> {
        let history = g.focus()?.history_with(&FocusFilter {
            workspace_id: None,
            monitor_id: None,
            limit: Some(256),
        })?;
        let mut ids: Vec<String> = history
            .iter()
            .filter_map(|client| client.id().ok())
            .collect();
        let mut clients = history;
        for client in g.clients()?.to_list()? {
            let Ok(id) = client.id() else {
                continue;
            };
            if ids.contains(&id) {
                continue;
            }
            ids.push(id);
            clients.push(client);
        }
        Ok(clients)
    };
    // The tree's window nodes carry the identifier a capture names a window by; the client's `id` is the node's number.
    let toplevels: std::collections::HashMap<u64, String> = g
        .host()
        .windows()
        .map(|nodes| {
            nodes
                .iter()
                .map(|node| {
                    (
                        node.id().0,
                        node.get_text("toplevel_id").unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let top_first = tree_order(g.host());
    match listed() {
        Ok(clients) => listed_windows(
            stacked(
                clients
                    .iter()
                    .filter_map(|client| {
                        Some(Seen {
                            id: client.id().ok()?.parse().ok()?,
                            alive: client.alive().unwrap_or(false),
                            visible: client.visible().unwrap_or(false),
                            minimised: client.minimised().unwrap_or(false),
                            x: client.x().unwrap_or(0.0),
                            y: client.y().unwrap_or(0.0),
                            width: client.width().ok()?,
                            height: client.height().ok()?,
                            title: client.title().unwrap_or_default(),
                            app_id: client.app_id().unwrap_or_default(),
                        })
                    })
                    .collect(),
                &top_first,
            ),
            &toplevels,
        ),
        Err(error) => {
            g.host().say(
                LogLevel::Warn,
                &format!("capture: the windows could not be listed: {error}"),
            );
            Vec::new()
        }
    }
}

/// The window nodes of the tree, the topmost first. The compositor paints depth first, so the walk of the tree from its root (a
/// node before its children, the siblings in order) lists the windows back to front, and a window no plugin has parented, which
/// the compositor counts as topmost, comes after them by node id: the stock focus and raise policy makes each raised window the
/// last child of the root. Empty when the tree cannot be read.
fn tree_order(host: &gnoblin::Host) -> Vec<u64> {
    let Ok(root) = host.root() else {
        return Vec::new();
    };
    let mut order = Vec::new();
    let mut walk = vec![root];
    while let Some(node) = walk.pop() {
        if node.class_name().is_ok_and(|class| class == "window") {
            order.push(node.id().0);
        }
        if let Ok(children) = node.children() {
            walk.extend(children.into_iter().rev());
        }
    }
    let mut unparented: Vec<u64> = host
        .windows()
        .map(|nodes| nodes.iter().map(|node| node.id().0).collect())
        .unwrap_or_default();
    unparented.sort_unstable();
    let placed: Vec<u64> = unparented
        .into_iter()
        .filter(|id| !order.contains(id))
        .collect();
    order.extend(placed);
    order.reverse();
    order
}

/// `seen` with the windows `top_first` places first, in its order. The rest keep the order they came in (the focus history),
/// after the ones the tree placed.
fn stacked(mut seen: Vec<Seen>, top_first: &[u64]) -> Vec<Seen> {
    seen.sort_by_key(|window| {
        top_first
            .iter()
            .position(|id| *id == window.id)
            .unwrap_or(usize::MAX)
    });
    seen
}

/// What the compositor says of one window, before the window target lists it.
struct Seen {
    id: u64,
    alive: bool,
    visible: bool,
    minimised: bool,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    title: String,
    app_id: String,
}

/// The windows of `seen`, in its order, that a person could see: alive, shown, not minimised and with an area. `toplevels` maps a
/// window's node to the identifier a capture names it by; a window the list does not have yet is kept with an empty one.
fn listed_windows(
    seen: Vec<Seen>,
    toplevels: &std::collections::HashMap<u64, String>,
) -> Vec<Window> {
    seen.into_iter()
        .filter(|window| {
            window.alive
                && window.visible
                && !window.minimised
                && window.width > 0.0
                && window.height > 0.0
        })
        .map(|window| Window {
            id: window.id,
            toplevel_id: toplevels.get(&window.id).cloned().unwrap_or_default(),
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
            title: window.title,
            app_id: window.app_id,
        })
        .collect()
}

/// What `capture::configure` takes: a JSON object of preferences, with `region` an object of `x`, `y`, `width` and `height`.
/// The preferences to change and the region to set.
type Changes = (Vec<(String, String)>, Option<Region>);

/// What a region that is not whole numbers under exactly these four names is refused with (`CaptureOptions.validate`); one that does
/// not fit the output is refused with the same words.
const BAD_REGION: &str = "Region must fit inside the selected screen and be at least 2 by 2 pixels";

/// A JSON number with no fraction (`Number.isInteger`).
fn whole(value: &serde_json::Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|number| number.fract() == 0.0 && number.abs() < 1e15)
            .map(|number| number as i64)
    })
}

fn parse_region(value: &serde_json::Value) -> Result<Region, String> {
    let object = value
        .as_object()
        .filter(|object| object.len() == 4)
        .ok_or(BAD_REGION)?;
    let number = |name: &str| {
        object
            .get(name)
            .and_then(whole)
            .map(|number| number as f64)
            .ok_or(BAD_REGION)
    };
    Ok(Region::new(
        number("x")?,
        number("y")?,
        number("width")?,
        number("height")?,
    ))
}

/// Reads a `configure` request as the old tool's `CaptureOptions.validate` did: an object, each value of exactly the type its key
/// has (a text for a choice, a whole number for a rate, delay or height, a boolean for a switch, an absolute path for the folder, an
/// object of whole numbers for the region), and no key it does not know. Whether a value is among the choices is for `Options`.
fn parse_configure(text: &str) -> Result<Changes, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Invalid request: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "Capture options must be an object".to_owned())?;
    let mut changes = Vec::new();
    let mut region = None;
    for (key, value) in object {
        let text = match key.as_str() {
            "region" => {
                region = Some(parse_region(value)?);
                continue;
            }
            "kind" | "target" | "format" | "quality" | "audio" | "encoder" => value
                .as_str()
                .ok_or_else(|| format!("Invalid {key}"))?
                .to_owned(),
            "fps" | "maxHeight" | "delay" => whole(value)
                .ok_or_else(|| format!("Invalid {key}"))?
                .to_string(),
            "cursor" | "copy" => value
                .as_bool()
                .ok_or_else(|| format!("{key} must be true or false"))?
                .to_string(),
            "directory" => value
                .as_str()
                .ok_or_else(|| "Output directory must be an absolute path".to_owned())?
                .to_owned(),
            _ => return Err(format!("Unknown capture option: {key}")),
        };
        changes.push((key.clone(), text));
    }
    Ok((changes, region))
}

/// What an export that changes something answers: the status, or `{"error"}` saying why it did not.
fn answered(core: &Core, done: Result<(), String>) -> Val {
    Val::Text(match done {
        Ok(()) => core.status(),
        Err(error) => serde_json::json!({ "error": error }).to_string(),
    })
}

/// The plugin: installs the chord and the exports, and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let setup = g.clone();
    let g = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let host = g.host().clone();
        let chores = bingux_shell_host::Chores::start(&host, "capture-chores");

        let dir = crate::client::Client::default_dir();
        if let Some(dir) = dir.clone() {
            // What a plugin that crashed or was reloaded left: pictures nobody can still be reading, of compositors that are gone (the
            // folder is shared by every session of the user). A worker that is still running keeps its state files, which it removes
            // itself when it ends.
            chores.run(move || {
                crate::client::sweep(
                    &dir,
                    std::time::SystemTime::now(),
                    &crate::client::process_alive,
                );
                Ok(())
            });
        }
        let program = bingux_shell_host::install::libexec_program(
            "BINGUX_SHELL_CLIENT",
            "bingux-shell-client",
        );
        let clipboard = bingux_shell_host::install::libexec_program(
            "BINGUX_IMAGE_CLIPBOARD",
            "bingux-image-clipboard",
        );
        let worker: Box<dyn Worker> = Box::new(crate::client::Client::new(
            host.clone(),
            program,
            dir,
            chores.clone(),
        ));
        let store = Store::from_env();
        let options = store.as_ref().map_or_else(Options::default, Store::load);
        let handle = shell.handle();
        let caps_handle = handle.clone();
        let lister = g.clone();
        let core = Core::new(
            handle,
            Tool::new(options),
            store,
            Box::new({
                let host = host.clone();
                move || bingux_shell_host::outputs(&host)
            }),
            Box::new(move || caps_handle.caps()),
            Box::new(move || windows(&lister)),
            Box::new(Events { host: host.clone() }),
            worker,
            Some(clipboard),
            chores,
        );
        core.refresh_capabilities();
        if let Err(error) = listen(&g, &core) {
            host.say(
                LogLevel::Warn,
                &format!("capture: it could not listen to the compositor: {error}"),
            );
        }
    })
}

/// The chord, the exports and the panel events.
fn listen(g: &Gnoblin, core: &Rc<Core>) -> gnoblin::Result<()> {
    let host = g.host();
    let seat = g.input()?.primary()?;
    {
        let core = Rc::clone(core);
        seat.bind_with(
            KEY,
            Some(move |_: &Gnoblin, _event| {
                core.shortcut();
                Ok(true)
            }),
            None,
        )?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::open", move |_| {
            Ok(answered(&core, core.try_open()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::open_options", move |_| {
            Ok(answered(&core, core.open_options()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::close", move |_| {
            core.close();
            Ok(Val::Text(core.status()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::status", move |_| Ok(Val::Text(core.status())))?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::request_interactive", move |args| {
            Ok(Val::Text(core.request_interactive(&arg_text(args, 0))))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::request_desktop", move |args| {
            Ok(Val::Text(core.request_desktop(&arg_text(args, 0))))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::request_result", move |args| {
            Ok(Val::Text(core.request_result(&arg_text(args, 0))))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::request_cancel", move |args| {
            Ok(Val::Text(core.request_cancel(&arg_text(args, 0))))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::take", move |_| {
            Ok(Val::Text(core.press_shutter()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::stop", move |args| {
            core.stop(arg_text(args, 0).parse::<f64>().ok());
            Ok(Val::Text(core.status()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::options", move |_| {
            Ok(Val::Text(core.options_json()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::configure", move |args| {
            let done = parse_configure(&arg_text(args, 0))
                .and_then(|(changes, region)| core.configure(&changes, region));
            Ok(answered(&core, done))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::show", move |args| {
            let done = core.show(&arg_text(args, 0), &arg_text(args, 1));
            Ok(answered(&core, done))
        })?;
    }
    {
        let core = Rc::clone(core);
        panels::listen(
            host,
            "capture",
            |panel| panel == "capture",
            move |_| core.close(),
        );
    }
    {
        let core = Rc::clone(core);
        let changed: Rc<dyn Fn()> = Rc::new(move || core.outputs_changed());
        bingux_shell_host::on_outputs_change(host, &changed)?;
    }
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(String, String)> {
        parse_configure(text).expect("accepted").0
    }

    #[test]
    fn a_request_of_the_right_types_is_read_whole() {
        let (changes, region) = parse_configure(
            r#"{"fps":15,"copy":false,"cursor":true,"directory":"/tmp/captures","kind":"recording","delay":3.0,"region":{"x":0,"y":0,"width":1920,"height":1080}}"#,
        )
        .expect("accepted");
        assert!(changes.contains(&("fps".to_owned(), "15".to_owned())));
        assert!(changes.contains(&("copy".to_owned(), "false".to_owned())));
        assert!(changes.contains(&("cursor".to_owned(), "true".to_owned())));
        assert!(changes.contains(&("directory".to_owned(), "/tmp/captures".to_owned())));
        assert!(changes.contains(&("kind".to_owned(), "recording".to_owned())));
        assert!(
            changes.contains(&("delay".to_owned(), "3".to_owned())),
            "a number with no fraction is a whole number"
        );
        assert_eq!(region, Some(Region::new(0.0, 0.0, 1920.0, 1080.0)));
        assert!(pairs("{}").is_empty());
    }

    #[test]
    fn a_value_of_the_wrong_type_is_refused_with_the_old_words() {
        for (request, error) in [
            (r#"{"copy":"false"}"#, "copy must be true or false"),
            (r#"{"cursor":"true"}"#, "cursor must be true or false"),
            (r#"{"cursor":1}"#, "cursor must be true or false"),
            (r#"{"delay":"3"}"#, "Invalid delay"),
            (r#"{"fps":24.5}"#, "Invalid fps"),
            (r#"{"maxHeight":true}"#, "Invalid maxHeight"),
            (r#"{"kind":1}"#, "Invalid kind"),
            (r#"{"audio":null}"#, "Invalid audio"),
            (
                r#"{"directory":5}"#,
                "Output directory must be an absolute path",
            ),
            (
                r#"{"constructor":"bad"}"#,
                "Unknown capture option: constructor",
            ),
            (r#"[]"#, "Capture options must be an object"),
            (r#"null"#, "Capture options must be an object"),
        ] {
            assert_eq!(parse_configure(request).unwrap_err(), error, "{request}");
        }
        assert!(
            parse_configure("{")
                .unwrap_err()
                .starts_with("Invalid request:")
        );
    }

    #[test]
    fn a_region_is_four_whole_numbers_under_their_names_and_nothing_else() {
        for region in [
            r#"{"x":1900,"y":0,"width":30}"#,
            r#"{"x":0,"y":0,"width":2,"height":2,"extra":1}"#,
            r#"{"x":0.5,"y":0,"width":4,"height":4}"#,
            r#"{"x":"0","y":0,"width":4,"height":4}"#,
            r#"[0,0,4,4]"#,
            r#"null"#,
        ] {
            assert_eq!(
                parse_configure(&format!(r#"{{"region":{region}}}"#)).unwrap_err(),
                BAD_REGION,
                "{region}"
            );
        }
    }

    fn seen(id: u64) -> Seen {
        Seen {
            id,
            alive: true,
            visible: true,
            minimised: false,
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
            title: format!("w{id}"),
            app_id: String::new(),
        }
    }

    #[test]
    fn the_tree_places_the_windows_and_the_focus_history_settles_the_rest() {
        // The history has the keyboard's window (3) first, then 1, 4 and 2; the tree has 2 raised last and 9 unplaced.
        let history = vec![seen(3), seen(1), seen(4), seen(2), seen(9)];
        let ids = |list: Vec<Seen>| list.iter().map(|w| w.id).collect::<Vec<_>>();
        assert_eq!(ids(stacked(history, &[2, 3, 1])), [2, 3, 1, 4, 9]);
        assert_eq!(
            ids(stacked(vec![seen(5), seen(6)], &[])),
            [5, 6],
            "with no tree the history stands"
        );
    }

    #[test]
    fn the_window_list_keeps_what_can_be_seen_and_a_window_not_yet_named() {
        let mut gone = seen(1);
        gone.alive = false;
        let mut hidden = seen(2);
        hidden.visible = false;
        let mut minimised = seen(3);
        minimised.minimised = true;
        let mut flat = seen(4);
        flat.height = 0.0;
        // The topmost window, mapped a moment ago: the toplevel list does not have it yet.
        let unnamed = seen(5);
        let named = seen(6);
        let toplevels = std::collections::HashMap::from([
            (1, "gnoblin-0000000000000001".to_owned()),
            (6, "gnoblin-0000000000000006".to_owned()),
            (7, String::new()),
        ]);
        let listed = listed_windows(
            vec![gone, hidden, minimised, flat, unnamed, named],
            &toplevels,
        );
        assert_eq!(
            listed.iter().map(|w| w.id).collect::<Vec<_>>(),
            [5, 6],
            "what is not shown is out, and the order is the one given"
        );
        assert!(!listed[0].pickable(), "no name yet: it cannot be chosen");
        assert_eq!(listed[0].toplevel_id, "");
        assert!(listed[1].pickable());
        assert_eq!(listed[1].toplevel_id, "gnoblin-0000000000000006");
    }
}
