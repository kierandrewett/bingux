//! `window-tools`: the window menu, the not-responding dialog, the display labels, the move and resize hint and the first-login
//! card of the Bingux shell, as one native Gnoblin plugin (`design/surfaces/window-tools.md`).
//!
//! What each does, and what decides it:
//!
//! - **The window menu** opens where the compositor's `menu` request says (a right click on a title bar, a client's own request),
//!   and at the top left of the focused window on `Alt+space`. Its rows are [`rows`]; its card is the shell's menu component, asked
//!   for by a small root that each output keeps ([`carrier`]).
//! - **The not-responding dialog** opens for a window whose `unresponsive` is set ([`unresponsive`]): Wait, or Force Quit, which
//!   ends the program that owns the window.
//! - **The display labels** are drawn on the outputs a request names ([`identify`]): the export `window-tools::identify` takes a
//!   JSON array of connector names and `window-tools::identify-hide` takes them away.
//! - **The move and resize hint** says what the arrow keys do while a window is moved or resized with them (the menu's Move and
//!   Resize, `Alt+F7` and `Alt+F8`), until the mode ends.
//! - **The workspace change label** ([`workspace`]) names the workspace a person has just changed to, on the output of the focused
//!   window, for 1.2 s. Like the OSD it sits `dock-clearance` (the dock's top from the bottom of the output) and 16 pixels up.
//! - **The first-login card** ([`intro`]) shows once; `window-tools::intro` (`show`, `dismiss` or `status`) opens or closes it.
//!
//! Gnoblin's bundled `window-menu` and `alerts` do the same jobs and bind the same keys, so turn them off when this runs:
//!
//! ```kdl
//! window-menu false
//! alerts false
//! window-tools {
//!     path "/path/to/libbingux_shell_window_tools.so"
//!     dock-clearance 104   // logical pixels from the bottom edge to the top of the dock, default 104
//! }
//! ```
//!
//! `dock-clearance` is the same key as the OSD's and the search's: where the workspace change label stands over the dock.

pub mod cards;
pub mod carrier;
pub mod identify;
pub mod intro;
pub mod live;
pub mod rows;
pub mod shortcuts;
pub mod style;
pub mod tools;
pub mod unresponsive;
pub mod workspace;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::Say;
use bingux_shell_host::panels::{self, Dismissals};
use bingux_shell_host::{Anchor, Band, Caps, Size, SurfaceSpec};
use gnoblin::stdlib::{ObjectsStdExt, Repositioning};
use gnoblin::tree::WindowRequest;
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::live::{Desktop, Live};
use crate::rows::Action;
use crate::tools::{Callbacks, Tools};

/// The chord that opens the focused window's menu at its top left corner.
const MENU_KEY: &str = "Alt+space";
/// The chords that move and resize the focused window with the arrow keys.
const MOVE_KEY: &str = "Alt+F7";
const RESIZE_KEY: &str = "Alt+F8";
/// The window menu's name in `bingux.panel.*` events.
pub const PANEL: &str = "window-menu";

/// The distance from the bottom edge to the top of the dock when the config says nothing: the dock's surface of 88 pixels, plus its
/// padding of 8 and the 8 pixels the QML adds (`dockTopFromBottom + dockPadding`). The OSD and the search have the same default.
pub const DOCK_CLEARANCE: u32 = 104;

/// A config setting that is a whole number.
fn whole(block: &gnoblin::config::Block, name: &str, default: u32) -> u32 {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.int().ok())
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(default)
}

/// The size of an output's carrier surface: it draws nothing, so it is as small as a root can be.
const CARRIER: u32 = 8;

fn arg_text(args: &[Val], at: usize) -> String {
    bingux_shell_host::args::text_or_empty(args, at)
}

/// The plugin: installs the carriers, listens to the compositor and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let dock_clearance = f64::from(whole(&g.config()?, "dock-clearance", DOCK_CLEARANCE));
    let setup = g.clone();
    let g = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let handle = shell.handle();
        let waker = shell.waker();
        let carriers: carrier::Carriers = Rc::new(RefCell::new(BTreeMap::new()));
        let tools_slot: Rc<RefCell<Option<Rc<Tools>>>> = Rc::new(RefCell::new(None));
        let dismissals = Dismissals::default();

        let mut spec = SurfaceSpec::new(
            "bingux-window-tools",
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
        let changed = Rc::clone(&tools_slot);
        let factory_carriers = Rc::clone(&carriers);
        let factory_dismissals = dismissals.clone();
        shell.add_surface(
            spec,
            Box::new(move |attach| {
                let changed = Rc::clone(&changed);
                carrier::content(
                    attach,
                    &factory_carriers,
                    &factory_dismissals,
                    Rc::new(move || {
                        if let Some(tools) = changed.borrow().as_ref() {
                            tools.outputs_changed();
                        }
                    }),
                )
            }),
        );

        let desktop = Live::new(&g);
        let caps_handle = handle.clone();
        let host = g.host().clone();
        let after_host = host.clone();
        let opened_host = host.clone();
        let log_host = host.clone();
        let tools = Tools::new(
            handle,
            waker,
            Rc::clone(&desktop) as Rc<dyn Desktop>,
            carriers,
            dismissals,
            dock_clearance,
            Callbacks {
                menu_opened: Rc::new(move || panels::opened(&opened_host, PANEL)),
                caps: Rc::new(move || -> Caps { caps_handle.caps() }),
                after: Rc::new(move |wait: Duration, run: Box<dyn FnOnce()>| {
                    let mut run = Some(run);
                    let _ = after_host.after(wait.as_millis() as u32, move |_| {
                        if let Some(run) = run.take() {
                            run();
                        }
                    });
                }),
                log: Rc::new(move |text: &str| log_host.say(LogLevel::Warn, text)),
            },
        );
        *tools_slot.borrow_mut() = Some(Rc::clone(&tools));
        if let Err(error) = listen(&g, &tools, desktop.as_ref()) {
            host.say(
                LogLevel::Warn,
                &format!("window-tools: it could not listen to the compositor: {error}"),
            );
        }
        // The first-login card waits for the outputs to have their surfaces, and for the text engine: a card made before it is
        // built in the turn the engine arrives, all of it at once.
        first_login_when_ready(&host, &tools, 1000, ENGINE_LOOKS);
    })
}

/// How long the first-login card waits between two looks at the text engine, and how many looks it takes before it shows anyway.
const ENGINE_WAIT_MS: u32 = 250;
const ENGINE_LOOKS: u32 = 40;

/// Shows the first-login card `wait` ms from now, or, if the text engine is not made by then, a little later (at most
/// [`ENGINE_LOOKS`] looks).
fn first_login_when_ready(host: &gnoblin::Host, tools: &Rc<Tools>, wait: u32, looks: u32) {
    let (host, tools) = (host.clone(), Rc::clone(tools));
    let again = host.clone();
    let _ = host.after(wait, move |_| {
        if looks == 0 || bingux_ui::embed::text_engine_ready() {
            tools.first_login();
        } else {
            first_login_when_ready(&again, &tools, ENGINE_WAIT_MS, looks - 1);
        }
    });
}

/// Everything the tools hear: window requests and states, the keyboard mode, keys and exports.
fn listen(g: &Gnoblin, tools: &Rc<Tools>, desktop: &dyn Desktop) -> gnoblin::Result<()> {
    let host = g.host();
    {
        let tools = Rc::clone(tools);
        host.on_window_request(move |_, window, request: &WindowRequest| {
            if request.name == "menu" {
                tools.open_menu(window.id().0, request.x, request.y);
            }
        })?;
    }
    {
        let tools = Rc::clone(tools);
        host.on_class_property_changed("window", "unresponsive", move |_, node, _| {
            tools.responsiveness(node.id().0, node.get_bool("unresponsive").unwrap_or(false));
        })?;
    }
    {
        let tools = Rc::clone(tools);
        host.on_node_destroyed("window", move |_, node| tools.closed(node.id().0))?;
    }
    // A window that hung before the plugin started.
    for client in g.clients()?.to_list()? {
        if client.unresponsive().unwrap_or(false)
            && let Some(id) = client.id().ok().and_then(|id| id.parse().ok())
        {
            tools.responsiveness(id, true);
        }
    }

    {
        // Another plugin's panel opened: the window menu goes.
        let tools = Rc::clone(tools);
        panels::listen(
            host,
            "window-tools",
            |panel| panel == PANEL,
            move |_| tools.close_menu(),
        );
    }

    let std = g.objects()?.std()?;
    let repositioning = Repositioning::get(&std)?;
    repositioning.start()?;
    {
        let tools = Rc::clone(tools);
        let ended = repositioning.on_ended(move |_, _, _| tools.hide_hint())?;
        host.on_shutdown(move |_| drop(ended))?;
    }

    let seat = g.input()?.primary()?;
    {
        let tools = Rc::clone(tools);
        seat.bind_with(
            MENU_KEY,
            Some(move |g: &Gnoblin, _event| {
                if let Some((id, (x, y))) = tools_focused(g) {
                    tools.open_menu(id, x, y);
                }
                Ok(true)
            }),
            None,
        )?;
    }
    for (key, action) in [(MOVE_KEY, Action::Move), (RESIZE_KEY, Action::Resize)] {
        let tools = Rc::clone(tools);
        seat.bind_with(
            key,
            Some(move |g: &Gnoblin, _event| {
                if let Some((id, _)) = tools_focused(g) {
                    tools.reposition(id, action);
                }
                Ok(true)
            }),
            None,
        )?;
    }
    let _ = desktop;
    watch_workspaces(g, tools)?;

    {
        let tools = Rc::clone(tools);
        host.export("window-tools::identify", move |args| {
            Ok(Val::Text(tools.identify(&arg_text(args, 0))))
        })?;
    }
    {
        let tools = Rc::clone(tools);
        host.export("window-tools::identify-hide", move |_| {
            Ok(Val::Text(tools.identify_hide()))
        })?;
    }
    {
        let tools = Rc::clone(tools);
        host.export("window-tools::shortcuts", move |args| {
            let (id, rest) = (arg_text(args, 1), arg_text(args, 2));
            Ok(Val::Text(match arg_text(args, 0).as_str() {
                "request" => tools.shortcuts_request(&id, &rest),
                "result" => tools.shortcuts_result(&id),
                "cancel" => tools.shortcuts_cancel(&id),
                other => serde_json::json!({
                    "ok": false,
                    "error": format!("Unknown shortcuts action {other}: use request, result or cancel"),
                })
                .to_string(),
            }))
        })?;
    }
    {
        let tools = Rc::clone(tools);
        host.export("window-tools::intro", move |args| {
            match arg_text(args, 0).as_str() {
                "show" => tools.show_intro(),
                "dismiss" => tools.dismiss_intro(),
                _ => {}
            }
            Ok(Val::Text(
                serde_json::json!({ "open": tools.intro_open() }).to_string(),
            ))
        })?;
    }
    {
        let tools = Rc::clone(tools);
        host.export("window-tools::menu", move |args| {
            Ok(Val::Text(tools.request_menu(&arg_text(args, 0))))
        })?;
    }
    Ok(())
}

/// Every workspace that is shown on an output makes the label name it, those there are now and those that join later.
fn watch_workspaces(g: &Gnoblin, tools: &Rc<Tools>) -> gnoblin::Result<()> {
    use gnoblin::stdlib::prelude::*;
    let workspaces = g.workspaces()?;
    for workspace in workspaces.list()? {
        watch_workspace(&workspace, tools)?;
    }
    let tools = Rc::clone(tools);
    workspaces
        .on_added(move |g, workspace| {
            if let Err(error) = watch_workspace(&workspace, &tools) {
                g.host().say(
                    LogLevel::Warn,
                    &format!("window-tools: a new workspace is not followed: {error}"),
                );
            }
        })?
        .keep();
    Ok(())
}

fn watch_workspace(
    workspace: &gnoblin::stdlib::Workspace,
    tools: &Rc<Tools>,
) -> gnoblin::Result<()> {
    let tools = Rc::clone(tools);
    let named = workspace.clone();
    workspace
        .on_shown(move |g, _output| {
            let (Ok(id), Ok(index), Ok(name)) = (named.id(), named.index(), named.name()) else {
                g.host().say(
                    LogLevel::Warn,
                    "window-tools: a shown workspace's id, index or name could not be read",
                );
                return;
            };
            tools.workspace_changed(workspace::Workspace {
                id,
                number: u32::try_from(index).map_or(0, |index| index + 1),
                name,
            });
        })?
        .keep();
    Ok(())
}

/// The focused window and its top left corner.
fn tools_focused(g: &Gnoblin) -> Option<(u64, (f64, f64))> {
    Live::new(g).focused()
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
