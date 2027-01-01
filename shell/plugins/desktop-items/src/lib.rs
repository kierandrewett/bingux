//! `desktop-items`: the files of the desktop folder, on the desktop of every output.
//!
//! ```kdl
//! desktop-items {
//!     path "/path/to/libbingux_shell_desktop_items.so"
//!     outputs "primary"   // "primary" (the default) or "all"
//!     icon-size 64        // 48, 64, 96, 128 or 192
//!     folder "/path"      // default: the XDG desktop folder
//! }
//! ```
//!
//! The desktop shows the contents of the desktop folder (`xdg-user-dir DESKTOP`, usually `~/Desktop`) as the Files app shows a
//! folder in its icon view: the tile is that view's own, and so are selection, the rubber band, the arrow keys, rename, the Trash
//! and the menu of a file. A `.desktop` launcher is the application it names, and starts through the launcher the dock uses; any
//! other file opens with its default application. Each file keeps its cell on a grid ([`store`]): dragging moves it, a restart
//! finds it where it was, a file added from outside takes the first free cell, and an application carried out of the dock and let
//! go on the desktop gets a launcher there.
//!
//! One surface per output at the background band, above the wallpaper and under the windows, in the room the bar and the dock
//! leave. A right press on the empty desktop is the wallpaper's menu ([`bingux_shell_host::desktop::MENU`]).
//!
//! `design/surfaces/desktop-items.md` has the facts.

pub mod config;
pub mod folder;
pub mod store;
pub mod surface;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use bingux_shell_host::Say;
use bingux_shell_host::desktop::{self, Dropped, MenuAt};
use bingux_shell_host::launch::{helper_program, launch_command};
use bingux_shell_host::panels::{self, Dismissals};
use bingux_shell_host::{
    Anchor, Attach, Band, Content, Outputs as SurfaceOutputs, Shell, Size, SurfaceSpec,
};
use bingux_ui::files::{Cell, cell_at};
use gnoblin::process::Stream;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::config::{Config, Outputs};
use crate::store::Store;
use crate::surface::{Actions, ItemsContent, Shown};

/// The surface's name; the output's connector is added by the host.
pub const SURFACE: &str = "bingux-desktop-items";

/// Anchored to every edge, so the surface is the room the bar and the dock leave.
const ALL_EDGES: Anchor = Anchor {
    top: true,
    right: true,
    bottom: true,
    left: true,
};

/// What the plugin does to the world: start a program, tell the other plugins.
pub trait World {
    /// Runs `command` detached.
    fn start(&self, command: &[String]);
    /// Says an event to the other plugins.
    fn say_menu(&self, at: &MenuAt);
    /// Logs a warning.
    fn warn(&self, message: &str);
}

/// The desktop items: the places of the files, the output surfaces, and the world.
#[derive(Clone)]
pub struct DesktopItems {
    config: Config,
    folder: PathBuf,
    store: Rc<Store>,
    world: Rc<dyn World>,
    shown: Rc<RefCell<Vec<Weak<Shown>>>>,
    menus: Dismissals,
}

impl DesktopItems {
    /// The desktop of `folder`, with its places in `store`.
    pub fn new(config: Config, folder: PathBuf, store: Rc<Store>, world: Rc<dyn World>) -> Self {
        Self {
            config,
            folder,
            store,
            world,
            shown: Rc::default(),
            menus: Dismissals::default(),
        }
    }

    /// The cells the files of the output `key` are in.
    pub fn cells(&self, key: &str) -> Arc<store::Cells> {
        self.store.cells(key)
    }

    /// The output surfaces that exist now.
    fn surfaces(&self) -> Vec<Rc<Shown>> {
        let mut shown = self.shown.borrow_mut();
        shown.retain(|one| one.strong_count() > 0);
        shown.iter().filter_map(Weak::upgrade).collect()
    }

    /// Another plugin's panel opened: the menus of the files go.
    pub fn close_menus(&self) {
        self.menus.ask();
    }

    /// An application was dropped on the desktop: its launcher is written into the folder and put in the cell under the drop.
    /// Returns where the launcher is, or why it could not be made.
    pub fn dropped(&self, dropped: &Dropped) -> Result<PathBuf, String> {
        let surface = self
            .surfaces()
            .into_iter()
            .find(|one| {
                let (x, y, width, height) = one.rect.get();
                dropped.x >= x && dropped.x < x + width && dropped.y >= y && dropped.y < y + height
            })
            .ok_or("the drop is not on a desktop")?;
        let (x, y, width, height) = surface.rect.get();
        let cell = cell_at(
            self.config.icon_px,
            (width as f32, height as f32),
            ((dropped.x - x) as f32, (dropped.y - y) as f32),
        );
        let launcher = folder::write_launcher(&self.folder, &dropped.desktop_id)?;
        let name = dropped.desktop_id.clone();
        if let Some(problem) = self.store.place(&surface.key, &[(name, cell)]) {
            self.world.warn(&problem);
        }
        surface.show(self.store.cells(&surface.key));
        Ok(launcher)
    }

    /// What the surface's handlers do.
    fn actions(&self) -> Rc<dyn Actions> {
        Rc::new(Wiring {
            store: Rc::clone(&self.store),
            world: Rc::clone(&self.world),
            shown: Rc::clone(&self.shown),
        })
    }

    /// Puts the desktop on `shell`: a surface on each output the settings name.
    pub fn install<S: bingux_shell_host::Stage>(&self, shell: &mut Shell<S>) {
        let mut spec = SurfaceSpec::new(SURFACE, Band::Background, ALL_EDGES, Size::default());
        spec.inset = true;
        spec.outputs = match self.config.outputs {
            Outputs::Primary => SurfaceOutputs::Primary,
            Outputs::All => SurfaceOutputs::All,
        };
        let me = self.clone();
        shell.add_surface(
            spec,
            Box::new(move |attach: &Attach| -> Box<dyn Content> {
                let key = match me.config.outputs {
                    Outputs::Primary => "primary".to_owned(),
                    Outputs::All => attach.output.connector.clone(),
                };
                let (content, shown) = ItemsContent::new(
                    attach,
                    me.actions(),
                    me.folder.clone(),
                    me.config.icon_px,
                    key.clone(),
                    me.store.cells(&key),
                    me.menus.register(),
                    me.config.reduced_motion,
                );
                me.shown.borrow_mut().push(Rc::downgrade(&shown));
                Box::new(content)
            }),
        );
    }
}

/// The surface's actions, joined to the plugin.
struct Wiring {
    store: Rc<Store>,
    world: Rc<dyn World>,
    shown: Rc<RefCell<Vec<Weak<Shown>>>>,
}

impl Actions for Wiring {
    fn open(&self, path: PathBuf) {
        let env = |name: &str| std::env::var(name).ok();
        let command = if path
            .extension()
            .is_some_and(|extension| extension == "desktop")
        {
            launch_command(
                &env,
                &helper_program(),
                &["--notify-errors"],
                &path.display().to_string(),
            )
        } else {
            vec!["xdg-open".to_owned(), path.display().to_string()]
        };
        self.world.start(&command);
    }

    fn place(&self, output: &str, placed: &[(String, Cell)]) {
        if let Some(problem) = self.store.place(output, placed) {
            self.world.warn(&problem);
        }
        let shown: Vec<Rc<Shown>> = self
            .shown
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        for one in shown.iter().filter(|one| one.key == output) {
            one.show(self.store.cells(output));
        }
    }

    fn menu(&self, at: &MenuAt) {
        self.world.say_menu(at);
    }
}

/// The world of a running session.
struct Live {
    host: Host,
}

impl World for Live {
    fn start(&self, command: &[String]) {
        let Some((program, arguments)) = command.split_first() else {
            return;
        };
        if let Err(error) = self
            .host
            .command(program.as_str())
            .args(arguments.iter().cloned())
            .stdout(Stream::Discard)
            .stderr(Stream::Discard)
            .spawn()
        {
            self.warn(&format!("{program} could not be started: {error}"));
        }
    }

    fn say_menu(&self, at: &MenuAt) {
        if let Err(error) = self.host.emit_event(desktop::MENU, &desktop::menu_args(at)) {
            self.warn(&format!("the desktop menu could not be asked for: {error}"));
        }
    }

    fn warn(&self, message: &str) {
        self.host
            .say(LogLevel::Warn, &format!("desktop-items: {message}"));
    }
}

thread_local! {
    /// The plugin's desktop: every native plugin shares one thread but each library has its own thread-locals, so what an event
    /// handler reaches is a thread-local.
    static ACTIVE: RefCell<Option<DesktopItems>> = const { RefCell::new(None) };
}

fn active() -> Option<DesktopItems> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// The plugin: reads its settings and the places of the files, installs the surfaces and runs the shell.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_host::install::init(g);
    let host = g.host();
    let env = |name: &str| std::env::var(name).ok();
    let (config, problems) = match g.config() {
        Ok(block) => Config::from_block(&block, &env),
        Err(error) => (
            Config::from_env(&env),
            vec![format!("the block could not be read: {error}")],
        ),
    };
    for problem in problems {
        host.say(LogLevel::Warn, &format!("desktop-items: {problem}"));
    }
    let Some(folder) = folder::desktop_folder(&config, &env) else {
        host.say(
            LogLevel::Warn,
            "desktop-items: there is no home folder and no `folder`, so there is no desktop to show",
        );
        return Ok(());
    };
    let state = config.state.clone().or_else(|| store::default_path(&env));
    let (store, problem) = Store::load(state);
    if let Some(problem) = problem {
        host.say(LogLevel::Warn, &format!("desktop-items: {problem}"));
    }
    let world: Rc<dyn World> = Rc::new(Live { host: host.clone() });
    let items = DesktopItems::new(config, folder, Rc::new(store), world);
    ACTIVE.with(|active| *active.borrow_mut() = Some(items.clone()));
    bingux_shell_host::on_shutdown(|| ACTIVE.with(|active| *active.borrow_mut() = None));
    // No other plugin's panel stays up under a menu of a file.
    panels::listen(
        host,
        "desktop-items",
        |_| false,
        |_| {
            if let Some(items) = active() {
                items.close_menus();
            }
        },
    );
    // An application carried out of the dock and let go on the desktop gets its launcher there.
    let heard = host.on_event(desktop::DROP_APP, |args| {
        if let (Some(dropped), Some(items)) = (desktop::dropped_of(args), active())
            && let Err(why) = items.dropped(&dropped)
        {
            items.world.warn(&format!(
                "{} was not put on the desktop: {why}",
                dropped.desktop_id
            ));
        }
        Ok(())
    });
    if let Err(error) = heard {
        host.say(
            LogLevel::Warn,
            &format!("desktop-items: drops on the desktop cannot be heard: {error}"),
        );
    }
    bingux_shell_host::start(g, move |shell| items.install(shell))
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
