//! The plugin: the core, the events it hears, the exports that open it and the input filter that reads the bare Super tap.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use bingux_shell_host::dock_edge::{self, Edge};
use bingux_shell_host::panels;
use bingux_shell_host::{Content, Handle, LateWaker, Nid, OutputInfo, Shell, Stage};
use gnoblin::config::Block;
use gnoblin::hooks::InputKind;
use gnoblin::{Gnoblin, Host, LogLevel, Val};

use crate::browser::{self, Focus};
use crate::content::CardContent;
use crate::core::{Config, Core, Emit, PreviewPrefs, Workers};
use crate::daemon::Daemon;
use crate::early::Early;
use crate::events;
use crate::feedback::Feedback;
use crate::preview_card::Controller;
use crate::tap::Tap;
use crate::thumbs::{self, Thumbs};

thread_local! {
    /// The card of this plugin. Every native plugin shares one thread, but each library has its own thread-locals, so what the
    /// events and the input filter's posts reach is a thread-local. Cleared when the generation retires, which ends the card's
    /// threads with it.
    static ACTIVE: RefCell<Option<Rc<Search>>> = const { RefCell::new(None) };
}

fn active() -> Option<Rc<Search>> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// A whole number the config block holds.
fn whole(block: &Block, name: &str, default: u32) -> u32 {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.int().ok())
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(default)
}

/// The outputs as the compositor has them now.
pub fn read_outputs(host: &Host) -> Vec<OutputInfo> {
    host.outputs()
        .map(|screens| {
            screens
                .iter()
                .map(|screen| OutputInfo {
                    id: Nid(screen.id().0),
                    connector: screen.get_text("connector").unwrap_or_default(),
                    x: screen.get_f64("x").unwrap_or(0.0),
                    y: screen.get_f64("y").unwrap_or(0.0),
                    width: screen.get_f64("width").unwrap_or(0.0),
                    height: screen.get_f64("height").unwrap_or(0.0),
                    scale: screen.get_f64("output_scale").unwrap_or(1.0),
                    enabled: screen.get_bool("enabled").unwrap_or(true),
                    primary: screen.get_bool("primary").unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Opens the card on the output `hint` names, or the primary one.
pub fn open(core: &Rc<RefCell<Core>>, handle: &Handle, hint: Option<&str>) {
    let begun = core
        .try_borrow_mut()
        .ok()
        .and_then(|mut core| core.begin_open(hint));
    let Some((output, rect)) = begun else {
        return;
    };
    let made = Rc::clone(core);
    let caps = handle.caps();
    crate::content::opaque_when_flat(&caps);
    let id = handle.open_popup_with(move || {
        let mut spec = made.try_borrow().ok()?.spec(rect);
        spec.hooks = Core::hooks(&made);
        let mut content =
            CardContent::new(Rc::clone(&made), (rect.width, rect.height), output.scale);
        spec.look = content.look(&caps);
        Some((spec, Box::new(content) as Box<dyn Content>))
    });
    if let Ok(mut core) = core.try_borrow_mut() {
        core.opened(id);
    }
}

/// The card's part of the plugin, with what it needs from the shell.
pub struct Search {
    core: Rc<RefCell<Core>>,
    handle: Handle,
}

impl Search {
    pub fn new(core: Core, handle: Handle) -> Self {
        let core = Rc::new(RefCell::new(core));
        core.borrow_mut().set_me(Rc::downgrade(&core));
        Self { core, handle }
    }

    pub fn core(&self) -> &Rc<RefCell<Core>> {
        &self.core
    }

    pub fn open(&self, hint: Option<&str>) {
        open(&self.core, &self.handle, hint);
    }

    pub fn close(&self) {
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.close();
        }
    }

    pub fn toggle(&self, hint: Option<&str>) {
        let is_open = self.core.try_borrow().is_ok_and(|core| core.is_open());
        if is_open {
            self.close();
        } else {
            self.open(hint);
        }
    }

    /// A `bingux.panel.request`: its action says what to do.
    pub fn requested(&self, action: &str, hint: Option<&str>) {
        match action {
            "open" => self.open(hint),
            "close" => self.close(),
            _ => self.toggle(hint),
        }
    }

    /// Another plugin's panel opened: this one goes.
    pub fn other_opened(&self) {
        self.close();
    }

    /// The dock's edge changed: the card keeps clear of it from its next opening.
    pub fn dock_changed(&self, edge: &Edge) {
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.follow_dock(edge);
        }
    }
}

fn text(args: &[Val], at: usize) -> Option<&str> {
    match args.get(at) {
        Some(Val::Text(text)) => Some(text),
        _ => None,
    }
}

/// Runs the plugin until the compositor stops it.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    // The preview worker is made below, before `start`: the install it is found from must be known first.
    bingux_shell_host::install::init(g);
    let block = g.config()?;
    let mut config = Config {
        bar_height: f64::from(whole(&block, "bar-height", 32)),
        ..Config::default()
    };
    if let Ok(loaded) = bingux_config::load() {
        config.previews = PreviewPrefs::of(&loaded.config.previews);
    }
    let late = LateWaker::new();
    let early = Early::new(late.clone());
    let daemon = Daemon::connect(config.socket.clone(), late.clone());
    let feedback = Feedback::start(late.clone(), true);
    let preview = Controller::new(
        block
            .get("helper-dir")
            .ok()
            .flatten()
            .and_then(|node| node.string().ok()),
        late.clone(),
    );
    let thumbs = Thumbs::start(late.clone(), thumbs::desktop());
    let host = g.host().clone();
    let events_g = g.clone();
    let emit: Emit = Rc::new(move |name, args| {
        if let Err(error) = events_g.emit_event(name, &args) {
            events_g.host().log_at(
                LogLevel::Warn,
                &format!("search: `{name}` was not sent: {error}"),
            );
        }
    });
    let focus: Focus = browser::live(g);
    let search: Rc<RefCell<Option<Rc<Search>>>> = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&search);
    let held = Arc::clone(&early);
    let outputs_host = host.clone();
    bingux_shell_host::on_shutdown(|| {
        ACTIVE.with(|active| active.borrow_mut().take());
        browser::retire();
    });
    bingux_shell_host::start(g, move |shell| {
        shell.bind(&late);
        let handle = shell.handle();
        let core = Core::new(
            config,
            Workers {
                daemon,
                feedback,
                preview,
                thumbs,
            },
            handle.clone(),
            Box::new(move || read_outputs(&outputs_host)),
            emit,
            focus,
            held,
        );
        *slot.borrow_mut() = Some(Rc::new(Search::new(core, handle)));
    })?;
    let Some(search) = search.borrow().clone() else {
        return Ok(());
    };
    ACTIVE.with(|active| *active.borrow_mut() = Some(Rc::clone(&search)));
    wire(g)?;
    dock_edge::follow(g.host(), "search", move |edge| {
        if let Some(search) = active() {
            search.dock_changed(&edge);
        }
    });
    install_tap(g, early);
    Ok(())
}

/// Reads the bare Super tap in the compositor's input path and toggles the card for each one, and holds the keys typed from the
/// tap until the card has the keyboard ([`crate::early`]). Every other event goes on: Super still reaches the client, and Super
/// with another key is that key's chord. The filter runs on the compositor's thread and only posts to the plugin thread; it never
/// touches the card. Gnoblin's bundled overview opens on the same tap: turn it off (`overview false`) in a session that runs
/// search.
fn install_tap(g: &Gnoblin, early: Arc<Early>) {
    let host = g.host();
    let tap = Arc::new(Tap::default());
    let poster = host.poster();
    let installed = host.input_filter(0, move |event, _| {
        let tapped = matches!(
            event.kind,
            InputKind::Key
                | InputKind::PointerButton
                | InputKind::PointerAxis
                | InputKind::PointerScroll
        ) && tap.tapped(event);
        let verdict = early.read(event, tapped);
        if tapped {
            // Dropped unrun when the generation retires first.
            let _ = poster.post(move |_| {
                if let Some(search) = active() {
                    search.toggle(None);
                }
            });
        }
        verdict
    });
    if let Err(error) = installed {
        host.log_at(
            LogLevel::Warn,
            &format!("search: the Super tap cannot be read, so it opens nothing: {error}"),
        );
    }
}

/// Subscribes the plugin to the events it answers and exports the ways to open it. The handlers look the card up when they run,
/// so none holds it past the generation.
fn wire(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    host.on_event(panels::REQUEST, move |args| {
        if text(args, 0) == Some(events::PANEL)
            && let Some(search) = active()
        {
            let hint = text(args, 6).filter(|connector| !connector.is_empty());
            search.requested(text(args, 1).unwrap_or("toggle"), hint);
        }
        Ok(())
    })?;
    panels::listen(
        host,
        "search",
        |panel| panel == events::PANEL,
        |_| {
            if let Some(search) = active() {
                search.other_opened();
            }
        },
    );
    host.on_event(events::DOCK_INTERACTED, move |_| {
        if let Some(search) = active() {
            search.close();
        }
        Ok(())
    })?;
    for (name, action) in [
        ("search::open", "open"),
        ("search::close", "close"),
        ("search::toggle", "toggle"),
    ] {
        host.export(name, move |_| {
            if let Some(search) = active() {
                search.requested(action, None);
            }
            Ok(Val::Text("ok".to_owned()))
        })?;
    }
    host.export("search::query", move |args| {
        let query = bingux_shell_host::args::text_or_empty(args, 0);
        if let Some(search) = active() {
            search.open(None);
            if let Ok(mut core) = search.core().try_borrow_mut() {
                core.type_text(&query);
            }
        }
        Ok(Val::Text("ok".to_owned()))
    })?;
    host.export("search::status", move |_| {
        let answer = match active() {
            Some(search) => search.core().try_borrow().map_or_else(
                // The core is held by a turn of the card at this moment: a card that is in a turn is open.
                |_| serde_json::json!({ "open": true }),
                |core| serde_json::json!({ "open": core.is_open(), "query": core.query() }),
            ),
            None => serde_json::json!({ "open": false }),
        };
        Ok(Val::Text(answer.to_string()))
    })?;
    Ok(())
}

/// A shell on any stage can host the plugin; the contract tests make one. `emit` hears the events the plugin sends and
/// `resolver` finds the pictures of files, where the compositor and the desktop's thumbnailers would.
pub fn install<S: Stage>(
    shell: &mut Shell<S>,
    config: Config,
    daemon: Daemon,
    late: &LateWaker,
    outputs: Box<dyn Fn() -> Vec<OutputInfo>>,
    emit: Emit,
    resolver: thumbs::Resolver,
) -> Search {
    shell.bind(late);
    let handle = shell.handle();
    let workers = Workers {
        daemon,
        feedback: Feedback::start(late.clone(), false),
        preview: Controller::new(None, late.clone()),
        thumbs: Thumbs::start(late.clone(), resolver),
    };
    let core = Core::new(
        config,
        workers,
        handle.clone(),
        outputs,
        emit,
        browser::none(),
        Early::new(late.clone()),
    );
    Search::new(core, handle)
}
