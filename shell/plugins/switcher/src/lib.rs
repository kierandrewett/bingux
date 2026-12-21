//! `switcher`: the Alt+Tab window chooser of the Bingux shell, as a Gnoblin program plugin.
//!
//! Two plugins make the switcher (`design/surfaces/switcher.md`): the native `switcher-keys` (`shell/native/switcher-keys`) owns
//! the chords and the held modifier, and this one draws the strip and focuses the window. Turn Gnoblin's bundled
//! `window-switcher` off when this runs, or both claim `Alt+Tab`.
//!
//! ```kdl
//! window-switcher false
//! switcher-keys {
//!     path "/path/to/libbingux_switcher_keys.so"
//! }
//! switcher {
//!     path "/path/to/bingux-shell-switcher"
//! }
//! ```
//!
//! The block takes no key. The switcher's two preferences are in `bingux/switcher.json` of the config directory, as before:
//! `enabled` (true) and `showDelay` (0 to 500 ms, 0), read again whenever the file changes. `BINGUX_REDUCED_MOTION=1` makes the
//! strip leave at once.
//!
//! The plugin exports `switcher::status`, which answers JSON (`active`, `shown`, `selected`, `windows`), and `switcher::close`.

pub mod apps;
pub mod badges;
pub mod desktop;
pub mod model;
pub mod prefs;
pub mod switcher;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use bingux_switcher_wire as wire;
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::apps::{AppInfo, Apps};
use crate::badges::{Badges, Stream};
use crate::desktop::gnoblin_desktop::Live;
use crate::switcher::{Switcher, Wiring};

thread_local! {
    /// The switcher of this plugin: a program plugin has one thread, so what the lookup thread answers to is a thread-local.
    static ACTIVE: RefCell<Option<Rc<Switcher>>> = const { RefCell::new(None) };
}

fn active() -> Option<Rc<Switcher>> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// The lookup thread found an application. Runs on the plugin's thread.
fn app_found(app_id: String, info: AppInfo) {
    if let Some(switcher) = active()
        && switcher.learn_app(app_id, info)
    {
        switcher.refresh();
    }
}

/// The audio meter listed the playing streams. Runs on the plugin's thread.
fn streams_found(streams: Vec<Stream>) {
    if let Some(switcher) = active() {
        switcher.streams_changed(streams);
    }
}

fn reduced_motion_env() -> bool {
    std::env::var("BINGUX_REDUCED_MOTION").is_ok_and(|value| value == "1")
}

/// How often the preferences file is looked at.
const PREFS_POLL_MS: u32 = 1000;

fn watch_prefs(
    g: Gnoblin,
    switcher: Rc<Switcher>,
    watch: Rc<RefCell<prefs::Watch>>,
    path: PathBuf,
) {
    if let Some(text) = watch.borrow_mut().changed(&path) {
        match prefs::parse(&text) {
            Ok(prefs) => {
                switcher.set_prefs(prefs);
                let _ = g.emit_event(wire::ENABLE, &[Val::Bool(prefs.enabled)]);
            }
            Err(why) => g.host().log_at(
                LogLevel::Warn,
                &format!(
                    "switcher: keeping the previous settings, {} is invalid: {why}",
                    path.display()
                ),
            ),
        }
    }
    let host = g.host().clone();
    let _ = host.after(PREFS_POLL_MS, move |_| {
        watch_prefs(
            g.clone(),
            Rc::clone(&switcher),
            Rc::clone(&watch),
            path.clone(),
        );
    });
}

/// The plugin: installs the switcher, listens for the key plugin and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let poster = host.poster();
    let g = g.clone();
    let setup = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let handle = shell.handle();
        let waker = shell.waker();
        let apps = Rc::new(Apps::start(
            move |run| {
                let _ = poster.post(move |_| run());
            },
            app_found,
        ));
        let badges = Rc::new(Badges::new(badges::history_path()));
        let meter_poster = poster;
        badges::start_meter(
            move |run| {
                let _ = meter_poster.post(move |_| run());
            },
            streams_found,
        );
        let desktop: Rc<dyn desktop::Desktop> = Rc::new(Live::new(&g));
        let announce = g.clone();
        let wiring = Wiring {
            desktop,
            handle,
            waker,
            apps,
            badges,
            announce_end: Box::new(move || {
                let _ = announce.emit_event(wire::END, &[]);
            }),
            reduced_motion: reduced_motion_env(),
        };
        // A card's press reaches the switcher through this, which is filled in once the switcher exists.
        let picked: Rc<RefCell<Weak<Switcher>>> = Rc::new(RefCell::new(Weak::new()));
        let pick = Rc::clone(&picked);
        let switcher = Switcher::new(
            wiring,
            Rc::new(move |index| {
                if let Some(switcher) = pick.borrow().upgrade() {
                    switcher.pick(index);
                }
            }),
        );
        *picked.borrow_mut() = Rc::downgrade(&switcher);
        ACTIVE.with(|active| *active.borrow_mut() = Some(Rc::clone(&switcher)));
        if let Err(error) = listen(&g, &switcher) {
            g.host().log_at(
                LogLevel::Warn,
                &format!("switcher: it could not listen to the key plugin: {error}"),
            );
        }
    })
}

/// Everything the switcher hears: the key plugin, the windows and the preferences file.
fn listen(g: &Gnoblin, switcher: &Rc<Switcher>) -> gnoblin::Result<()> {
    let host = g.host();
    {
        let switcher = Rc::clone(switcher);
        let _ = g.on_event(wire::STEP, move |_, args| {
            let (Some(Val::Int(delta)), Some(Val::Bool(first))) = (args.first(), args.get(1))
            else {
                return Ok(());
            };
            if let Some(step) = wire::Step::from_args(*delta, *first) {
                switcher.step(step.delta < 0);
            }
            Ok(())
        })?;
    }
    {
        let switcher = Rc::clone(switcher);
        let _ = g.on_event(wire::COMMIT, move |_, _| {
            switcher.commit();
            Ok(())
        })?;
    }
    {
        let switcher = Rc::clone(switcher);
        let _ = g.on_event(wire::CANCEL, move |_, _| {
            switcher.cancel();
            Ok(())
        })?;
    }
    {
        let (switcher, g) = (Rc::clone(switcher), g.clone());
        let _ = g.clone().on_event(wire::KEYS_READY, move |_, _| {
            let _ = g.emit_event(wire::ENABLE, &[Val::Bool(switcher.prefs().enabled)]);
            Ok(())
        })?;
    }
    {
        let switcher = Rc::clone(switcher);
        host.on_node_destroyed("window", move |_, _| switcher.refresh())?;
    }
    {
        let switcher = Rc::clone(switcher);
        host.on_class_property_changed("window", "title", move |_, _, _| switcher.refresh())?;
    }
    // A window that had no size when the strip came (its first buffer not yet there) gets its picture when it has one, and a
    // window that resizes while the strip is up is laid out again.
    for property in ["width", "height"] {
        let switcher = Rc::clone(switcher);
        host.on_class_property_changed("window", property, move |_, _, _| switcher.refresh())?;
    }
    {
        let switcher = Rc::clone(switcher);
        let _ = host.export("switcher::status", move |_| {
            Ok(Val::Text(switcher.status()))
        })?;
    }
    {
        let switcher = Rc::clone(switcher);
        let _ = host.export("switcher::close", move |_| {
            switcher.close();
            Ok(Val::Bool(true))
        })?;
    }
    if let Some(path) = prefs::path() {
        watch_prefs(
            g.clone(),
            Rc::clone(switcher),
            Rc::new(RefCell::new(prefs::Watch::new())),
            path,
        );
    }
    // The key plugin may have started first: say what is wanted now, and again when it says it started.
    let _ = g.emit_event(wire::ENABLE, &[Val::Bool(switcher.prefs().enabled)]);
    Ok(())
}
