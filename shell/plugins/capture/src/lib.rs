//! `capture`: the screenshot and recording tool of the Bingux shell, as a native Gnoblin plugin (`design/surfaces/capture.md`).
//!
//! ```kdl
//! capture {
//!     path "/path/to/libbingux_shell_capture.so"
//! }
//! ```
//!
//! The block takes no key. `Alt+S` opens the selector over every output and the toolbar on the first, and closes it again. The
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
//! | `capture::status`            | export    | JSON: `opened`, `state`, `optionsOpen`, `ready`, `kind`, `target`, `screen`, `region`, `message` |
//! | `capture::options`           | export    | JSON: the thirteen preferences                                                              |
//! | `capture::configure`         | export    | takes JSON text of preferences and a `region`; checked whole, then applied; answers the status or `{"error"}` |
//! | `capture::show`              | export    | takes a `kind` and a `target`, and opens                                                    |
//! | `bingux.capture.take`        | event out | a capture was asked for: the request as JSON (never, while `ready` is false)                |
//! | `bingux.panel.opened/closed` | event out | `"capture"` when the selector came or went                                                  |
//! | `bingux.panel.opened`        | event in  | another panel opened, so the selector closes                                                |
//!
//! # What it does not do
//!
//! It cannot take a picture. Gnoblin has no call that gives a plugin an output's pixels or writes them to a file, no recording, no
//! clipboard, no notification with actions and no file chooser for a plugin, so the shutter stays off, the selector shows the live
//! desktop under its shade and says so at the top, and the Save to row says why it cannot choose a folder.
//! `design/surfaces/capture.md` lists what the QML needs from each.

pub mod layout;
pub mod options;
pub mod region;
pub mod state;
pub mod store;
pub mod surface;
pub mod tip;
pub mod tool;

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::{Anchor, Band, Outputs, Size, SurfaceSpec};
use gnoblin::{Client, FocusFilter, Gnoblin, LogLevel, Val};

use crate::options::Options;
use crate::region::Region;
use crate::store::Store;
use crate::surface::{Carrier, Core, Outside};
use crate::tool::{TakeRequest, Tool, Window};

/// The chord that opens the selector and closes it again.
const KEY: &str = "Alt+s";

/// The size of the carrier surface: it draws nothing and takes nothing, so it is as small as a surface can be.
const CARRIER: u32 = 8;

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
        let name = if open {
            "bingux.panel.opened"
        } else {
            "bingux.panel.closed"
        };
        if let Err(error) = self
            .host
            .emit_event(name, &[Val::Text("capture".to_owned())])
        {
            self.warn(&format!("capture: {name} could not be sent: {error}"));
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

    fn warn(&self, text: &str) {
        self.host.log_at(LogLevel::Warn, text);
    }
}

/// The windows the window target lists, the one with the keyboard first, then the ones before it, then those that never had it.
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
    match listed() {
        Ok(clients) => clients
            .iter()
            .filter(|client| {
                client.alive().unwrap_or(false)
                    && client.visible().unwrap_or(false)
                    && !client.minimised().unwrap_or(false)
            })
            .filter_map(|client| {
                let width = client.width().ok()?;
                let height = client.height().ok()?;
                if width <= 0.0 || height <= 0.0 {
                    return None;
                }
                Some(Window {
                    id: client.id().ok()?.parse().ok()?,
                    x: client.x().unwrap_or(0.0),
                    y: client.y().unwrap_or(0.0),
                    width,
                    height,
                    title: client.title().unwrap_or_default(),
                    app_id: client.app_id().unwrap_or_default(),
                })
            })
            .collect(),
        Err(error) => {
            g.host().log_at(
                LogLevel::Warn,
                &format!("capture: the windows could not be listed: {error}"),
            );
            Vec::new()
        }
    }
}

/// What `capture::configure` takes: a JSON object of preferences, with `region` an object of `x`, `y`, `width` and `height`.
fn parse_configure(text: &str) -> Result<(Vec<(String, String)>, Option<Region>), String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Invalid request: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "Invalid request".to_owned())?;
    let mut changes = Vec::new();
    let mut region = None;
    for (key, value) in object {
        if key == "region" {
            let number = |name: &str| value.get(name).and_then(serde_json::Value::as_f64);
            let (Some(x), Some(y), Some(width), Some(height)) =
                (number("x"), number("y"), number("width"), number("height"))
            else {
                return Err("Region must have x, y, width and height".to_owned());
            };
            region = Some(Region::new(x, y, width, height));
            continue;
        }
        let text = match value {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Bool(flag) => flag.to_string(),
            serde_json::Value::Number(number) => number.to_string(),
            _ => return Err(format!("Invalid {key}")),
        };
        changes.push((key.clone(), text));
    }
    Ok((changes, region))
}

/// The plugin: installs the carrier, the chord and the exports, and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let setup = g.clone();
    let g = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let host = g.host().clone();
        let outputs = Rc::new(RefCell::new(Vec::new()));
        let mut spec = SurfaceSpec::new(
            "bingux-capture",
            Band::Overlay,
            Anchor {
                top: true,
                left: true,
                ..Anchor::default()
            },
            Size {
                width: CARRIER,
                height: CARRIER,
            },
        );
        spec.input = false;
        spec.draws = false;
        spec.outputs = Outputs::All;
        let known = Rc::clone(&outputs);
        shell.add_surface(
            spec,
            Box::new(move |attach| Box::new(Carrier::new(&known, attach))),
        );

        let store = Store::from_env();
        let options = store.as_ref().map_or_else(Options::default, Store::load);
        let handle = shell.handle();
        let caps_handle = handle.clone();
        let lister = g.clone();
        let core = Core::new(
            handle,
            Tool::new(options),
            store,
            outputs,
            Box::new(move || caps_handle.caps()),
            Box::new(move || windows(&lister)),
            Box::new(Events { host: host.clone() }),
        );
        if let Err(error) = listen(&g, &core) {
            host.log_at(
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
            core.open();
            Ok(Val::Text(core.status()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::open_options", move |_| {
            core.open_options();
            Ok(Val::Text(core.status()))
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
        host.export("capture::options", move |_| {
            Ok(Val::Text(core.options_json()))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::configure", move |args| {
            let answer = match parse_configure(&arg_text(args, 0))
                .and_then(|(changes, region)| core.configure(&changes, region))
            {
                Ok(()) => core.status(),
                Err(error) => serde_json::json!({ "error": error }).to_string(),
            };
            Ok(Val::Text(answer))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("capture::show", move |args| {
            let changes = vec![
                ("kind".to_owned(), arg_text(args, 0)),
                ("target".to_owned(), arg_text(args, 1)),
            ];
            let answer = match core.configure(&changes, None) {
                Ok(()) => {
                    core.open();
                    core.status()
                }
                Err(error) => serde_json::json!({ "error": error }).to_string(),
            };
            Ok(Val::Text(answer))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.on_event("bingux.panel.opened", move |args| {
            if arg_text(args, 0) != "capture" {
                core.close();
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
