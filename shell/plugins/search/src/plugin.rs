//! The plugin: the core, the events it hears and the exports that open it.

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::{Content, Handle, LateWaker, Nid, OutputInfo, Shell, Stage};
use gnoblin::config::Block;
use gnoblin::{Gnoblin, Host, LogLevel, Val};

use crate::browser::{self, Focus};
use crate::content::CardContent;
use crate::core::{Config, Core, Emit, PreviewPrefs, Workers};
use crate::daemon::Daemon;
use crate::events;
use crate::feedback::Feedback;
use crate::preview_card::Controller;
use crate::thumbs::{self, Thumbs};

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
    crate::content::opaque_when_flat(&handle.caps());
    let id = handle.open_popup_with(move || {
        let mut spec = made.try_borrow().ok()?.spec(rect);
        spec.hooks = Core::hooks(&made);
        let content = CardContent::new(Rc::clone(&made), (rect.width, rect.height), output.scale);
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
    pub fn other_opened(&self, panel: &str) {
        if panel != events::PANEL {
            self.close();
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
    let block = g.config()?;
    let mut config = Config {
        bar_height: f64::from(whole(&block, "bar-height", 32)),
        dock_clearance: f64::from(whole(&block, "dock-clearance", 104)),
        ..Config::default()
    };
    if let Ok(loaded) = bingux_config::load() {
        config.previews = PreviewPrefs::of(&loaded.config.previews);
    }
    let late = LateWaker::new();
    let daemon = Daemon::connect(config.socket.clone(), late.clone());
    let feedback = Feedback::start(late.clone(), true);
    let preview = Controller::new(
        block
            .get("helper-dir")
            .ok()
            .flatten()
            .and_then(|node| node.string().ok())
            .as_deref(),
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
    let outputs_host = host.clone();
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
        );
        *slot.borrow_mut() = Some(Rc::new(Search::new(core, handle)));
    })?;
    let Some(search) = search.borrow().clone() else {
        return Ok(());
    };
    wire(g, &search)
}

/// Subscribes the plugin to the events it answers and exports the ways to open it.
fn wire(g: &Gnoblin, search: &Rc<Search>) -> gnoblin::Result<()> {
    let tapped = Rc::clone(search);
    std::mem::forget(g.on_event(events::TAP, move |_, _| {
        tapped.toggle(None);
        Ok(())
    })?);
    let asked = Rc::clone(search);
    std::mem::forget(g.on_event(events::REQUEST, move |_, args| {
        if text(args, 0) == Some(events::PANEL) {
            let hint = text(args, 6).filter(|connector| !connector.is_empty());
            asked.requested(text(args, 1).unwrap_or("toggle"), hint);
        }
        Ok(())
    })?);
    let others = Rc::clone(search);
    std::mem::forget(g.on_event(events::OPENED, move |_, args| {
        if let Some(panel) = text(args, 0) {
            others.other_opened(panel);
        }
        Ok(())
    })?);
    let dock = Rc::clone(search);
    std::mem::forget(g.on_event(events::DOCK_INTERACTED, move |_, _| {
        dock.close();
        Ok(())
    })?);
    for (name, action) in [
        ("search::open", "open"),
        ("search::close", "close"),
        ("search::toggle", "toggle"),
    ] {
        let target = Rc::clone(search);
        g.host().export(name, move |_| {
            target.requested(action, None);
            Ok(Val::Text("ok".to_owned()))
        })?;
    }
    let target = Rc::clone(search);
    g.host().export("search::query", move |args| {
        let query = text(args, 0).unwrap_or_default().to_owned();
        target.open(None);
        if let Ok(mut core) = target.core().try_borrow_mut() {
            core.type_text(&query);
        }
        Ok(Val::Text("ok".to_owned()))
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
    );
    Search::new(core, handle)
}
