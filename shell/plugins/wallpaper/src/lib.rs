//! `wallpaper`: the picture under the windows of every output, and the menu that opens on a right click on the bare desktop.
//!
//! ```kdl
//! wallpaper {
//!     path "/path/to/libbingux_shell_wallpaper.so"
//! }
//! ```
//!
//! The block takes no other key: what picture to show is a Bingux preference (`desktop.wallpaper` in `bingux.toml`, which
//! Settings writes), and the motion follows the compositor's reduced-motion setting. These environment variables are read once,
//! as the QML shell reads them:
//!
//! | Variable                | Effect                                                                           |
//! | ----------------------- | -------------------------------------------------------------------------------- |
//! | `BINGUX_REDUCED_MOTION` | `1`: the picture appears at once, with no fade and no zoom                       |
//! | `BINGUX_CONTINUING`     | `1`: a session that continues one already showing the picture: no zoom on show   |
//! | `BINGUX_SETTINGS_BIN`   | The Settings program the menu opens, `bingux-settings` by default                |
//!
//! # What it makes
//!
//! On each output three surfaces at the background band, none of which reserves room:
//!
//! - two **layers** ([`surface`]), the picture on show and the one fading in. Each is a cover surface of the host: a frame that
//!   clips to the output, a layer node the fades and the zoom are played on by the compositor, and one buffer node per tile of the
//!   picture (more than one only when the output passes Gnoblin's limits on a buffer). The pictures are decoded off the plugin's
//!   thread at the output's own pixels ([`decode`], [`worker`]) and never made smaller.
//! - the **desktop** ([`desktop`]), a click catcher that draws nothing and opens the menu ([`menu`]) on a right press.
//!
//! With no picture set the layers are clear and the compositor's own background shows through.
//!
//! [`stage`] is the behaviour of the layers, with no host in it; [`surface`] joins it to the host.

pub mod decode;
pub mod desktop;
pub mod menu;
pub mod source;
pub mod stage;
pub mod surface;
pub mod system;
pub mod worker;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bingux_shell_host::Say;
use bingux_shell_host::desktop::{self as events, MenuAsks};
use bingux_shell_host::panels::{self, Dismissals};
use bingux_shell_host::ready::Ready;
use bingux_shell_host::{Anchor, Attach, Band, Content, Nid, Shell, Size, SurfaceSpec};
use gnoblin::{Gnoblin, LogLevel};

use crate::decode::Decoded;
use crate::desktop::Desktop;
use crate::menu::{Entry, Launcher, entries};
use crate::source::Resolved;
use crate::stage::{Settings, Ticket, Wanted};
use crate::surface::{Backend, Output, ROLE, Shared, TileContent};

/// What the environment says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Env {
    /// `BINGUX_CONTINUING=1`.
    pub continuing: bool,
    /// `BINGUX_REDUCED_MOTION=1`.
    pub reduced_motion: bool,
    /// `BINGUX_SETTINGS_BIN`, else `bingux-settings`.
    pub settings: String,
}

impl Env {
    /// The process's environment.
    pub fn from_process() -> Self {
        let flag = |name: &str| std::env::var(name).is_ok_and(|value| value == "1");
        Self {
            continuing: flag("BINGUX_CONTINUING"),
            reduced_motion: flag("BINGUX_REDUCED_MOTION"),
            settings: bingux_shell_host::install::program("BINGUX_SETTINGS_BIN", "bingux-settings"),
        }
    }
}

struct Inner {
    /// Whether the preferences were read yet; until then nothing is known to be wanted.
    read: bool,
    wanted: Option<Wanted>,
    next_id: u64,
    outputs: BTreeMap<Nid, Output>,
}

/// The wallpaper: what is wanted, and the stage of each output.
#[derive(Clone)]
pub struct Wallpaper {
    inner: Rc<RefCell<Inner>>,
    backend: Rc<dyn Backend>,
    base: Settings,
    entries: Rc<Vec<Entry>>,
    launcher: Rc<dyn Launcher>,
    /// The desktop menus, which another plugin's panel closes.
    menus: Dismissals,
    /// The mailboxes of the desktops, for a menu the desktop-items plugin asks for.
    asks: MenuAsks,
    /// What the session manager is told, when it hosts the session.
    ready: Option<Ready>,
}

impl Wallpaper {
    /// A wallpaper that decodes through `backend`, starts programs through `launcher` and tells `ready` how each output is
    /// getting on.
    pub fn new(
        env: &Env,
        backend: Rc<dyn Backend>,
        launcher: Rc<dyn Launcher>,
        ready: Option<Ready>,
    ) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                read: false,
                wanted: None,
                next_id: 1,
                outputs: BTreeMap::new(),
            })),
            backend,
            base: Settings {
                continuing: env.continuing,
                reduced: env.reduced_motion,
            },
            entries: Rc::new(entries(&env.settings)),
            launcher,
            menus: Dismissals::default(),
            asks: MenuAsks::default(),
            ready,
        }
    }

    /// Another plugin's panel opened: the desktop menu goes.
    pub fn close_menu(&self) {
        self.menus.ask();
    }

    /// The desktop-items plugin says a right press landed on an output's empty desktop: that output's menu opens there.
    pub fn open_menu(&self, at: &events::MenuAt) {
        self.asks.ask(at);
    }

    /// The shared state of the output `attach` is on, made when the output first has a tile.
    fn output(&self, attach: &Attach) -> Output {
        let mut inner = self.inner.borrow_mut();
        // An output that is gone has no tile left to hold its state.
        inner
            .outputs
            .retain(|_, output| Rc::strong_count(output) > 1);
        if let Some(output) = inner.outputs.get(&attach.output.id) {
            return Rc::clone(output);
        }
        let mut shared = Shared::new(
            attach.output.id,
            (attach.output.width, attach.output.height),
            self.base,
            Rc::clone(&self.backend),
            self.ready.clone(),
        );
        if inner.read {
            shared
                .stage
                .set_wanted(inner.wanted.clone(), Instant::now());
        }
        let output = Rc::new(RefCell::new(shared));
        inner.outputs.insert(attach.output.id, Rc::clone(&output));
        output
    }

    /// The shared state of an output, for the tests.
    pub fn output_of(&self, output: Nid) -> Option<Output> {
        self.inner.borrow().outputs.get(&output).cloned()
    }

    /// Puts the wallpaper on `shell`: the two layers, then the desktop over them.
    pub fn install<S: bingux_shell_host::Stage>(&self, shell: &mut Shell<S>) {
        for layer in 0..2 {
            let mut spec = SurfaceSpec::new(
                if layer == 0 {
                    "bingux-wallpaper a"
                } else {
                    "bingux-wallpaper b"
                },
                Band::Background,
                ALL_EDGES,
                Size::default(),
            );
            spec.cover = true;
            spec.input = false;
            let wallpaper = self.clone();
            shell.add_surface(
                spec,
                Box::new(move |attach: &Attach| -> Box<dyn Content> {
                    Box::new(TileContent::new(wallpaper.output(attach), layer, attach))
                }),
            );
        }
        let mut spec = SurfaceSpec::new(
            "bingux-wallpaper desktop",
            Band::Background,
            ALL_EDGES,
            Size::default(),
        );
        spec.draws = false;
        let (entries, launcher) = (Rc::clone(&self.entries), Rc::clone(&self.launcher));
        let menus = self.menus.clone();
        let asks = self.asks.clone();
        shell.add_surface(
            spec,
            Box::new(move |attach: &Attach| -> Box<dyn Content> {
                Box::new(Desktop::new(
                    attach,
                    Rc::clone(&entries),
                    Rc::clone(&launcher),
                    menus.register(),
                    asks.register(&attach.output.connector),
                ))
            }),
        );
        if let Some(ready) = &self.ready {
            ready.launched(&[ROLE]);
        }
    }

    /// The preferences were read and resolved: show the new picture, or none. The same picture again changes nothing.
    pub fn resolved(&self, resolved: Resolved, now: Instant) {
        let wanted = {
            let mut inner = self.inner.borrow_mut();
            let path = match resolved {
                Resolved::File(path) => Some(path),
                Resolved::None => None,
            };
            if inner.read && path.as_ref() == inner.wanted.as_ref().map(|wanted| &wanted.path) {
                return;
            }
            inner.read = true;
            inner.wanted = path.map(|path| {
                let id = inner.next_id;
                inner.next_id += 1;
                Wanted { id, path }
            });
            inner.wanted.clone()
        };
        let outputs: Vec<Output> = self.inner.borrow().outputs.values().cloned().collect();
        for output in outputs {
            let mut shared = output.borrow_mut();
            shared.stage.set_wanted(wanted.clone(), now);
            shared.apply();
            shared.wake();
        }
    }

    /// A decode finished.
    pub fn decoded(&self, ticket: Ticket, result: Result<Arc<Decoded>, String>, now: Instant) {
        let Some(output) = self.output_of(ticket.output) else {
            return;
        };
        let mut shared = output.borrow_mut();
        shared.stage.decoded(ticket, result, now);
        shared.apply();
        shared.wake();
    }
}

/// Anchored to every edge, so the surface is the output.
const ALL_EDGES: Anchor = Anchor {
    top: true,
    right: true,
    bottom: true,
    left: true,
};

thread_local! {
    /// The plugin's wallpaper: every native plugin shares one thread but each library has its own thread-locals, so what its workers answer to is a thread-local.
    static ACTIVE: RefCell<Option<Wallpaper>> = const { RefCell::new(None) };
}

fn active() -> Option<Wallpaper> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// The source worker resolved the picture. Runs on the plugin's thread.
pub(crate) fn resolved(resolved: Resolved, now: Instant) {
    if let Some(wallpaper) = active() {
        wallpaper.resolved(resolved, now);
    }
}

/// The decode worker finished a picture. Runs on the plugin's thread.
pub(crate) fn decoded(ticket: Ticket, result: Result<Arc<Decoded>, String>, now: Instant) {
    if let Some(wallpaper) = active() {
        wallpaper.decoded(ticket, result, now);
    }
}

/// The plugin: starts the workers, installs the surfaces and runs the shell until the generation retires.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_host::install::init(g);
    let host = g.host();
    let env = Env::from_process();
    let workers = match worker::Workers::start(host.poster()) {
        Ok(workers) => workers,
        Err(error) => {
            host.say(
                LogLevel::Warn,
                &format!("wallpaper: its threads could not be started: {error}"),
            );
            return Ok(());
        }
    };
    let launcher = Rc::new(system::System::new(host));
    let wallpaper = Wallpaper::new(
        &env,
        Rc::new(workers),
        launcher,
        Ready::from_env(host, ROLE),
    );
    ACTIVE.with(|active| *active.borrow_mut() = Some(wallpaper.clone()));
    // The workers stop with the wallpaper that owns them.
    bingux_shell_host::on_shutdown(|| ACTIVE.with(|active| *active.borrow_mut() = None));
    // The desktop menu opens by a press on the bare desktop and no other plugin's panel stays up under it.
    panels::listen(
        host,
        "wallpaper",
        |_| false,
        |_| {
            if let Some(wallpaper) = active() {
                wallpaper.close_menu();
            }
        },
    );
    // The desktop-items plugin owns the files on the desktop, so a right press on the empty desktop reaches it first, and it asks
    // for the menu that is this plugin's.
    if let Err(error) = host.on_event(events::MENU, |args| {
        if let (Some(at), Some(wallpaper)) = (events::menu_of(args), active()) {
            wallpaper.open_menu(&at);
        }
        Ok(())
    }) {
        host.say(
            LogLevel::Warn,
            &format!("wallpaper: the desktop menu requests cannot be heard: {error}"),
        );
    }
    bingux_shell_host::start(g, move |shell| wallpaper.install(shell))
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
