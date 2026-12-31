//! `switcher`: the Alt+Tab window chooser of the Bingux shell, as a native Gnoblin plugin.
//!
//! One plugin owns the chords and the held modifier ([`chords`], an input filter on the compositor's input path) and draws the
//! strip and focuses the window (`design/surfaces/switcher.md`). Turn Gnoblin's bundled `window-switcher` off when this runs, or
//! both claim `Alt+Tab`.
//!
//! ```kdl
//! window-switcher false
//! switcher {
//!     path "/path/to/libbingux_shell_switcher.so"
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
pub mod chords;
pub mod desktop;
pub mod keys;
pub mod model;
pub mod prefs;
pub mod switcher;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use gnoblin::{Gnoblin, LogLevel, Val};

use bingux_shell_host::Say;
use bingux_shell_host::panels;
use bingux_shell_host::sound::Sound;

use crate::apps::{AppInfo, Apps};
use crate::badges::{Badges, Sender, Stream};
use crate::chords::Chords;
use crate::desktop::gnoblin_desktop::Live;
use crate::switcher::{Switcher, Wiring};

/// The switcher's name in `bingux.panel.*` events.
pub const PANEL: &str = "switcher";

thread_local! {
    /// The switcher of this plugin: every native plugin shares one thread, but each library has its own thread-locals, so what the lookup thread answers to is a thread-local.
    static ACTIVE: RefCell<Option<Rc<Switcher>>> = const { RefCell::new(None) };
    /// The sound: dropped when the generation retires, which kills the audio meter and tells its thread to end if this plugin owns it.
    static SOUND: RefCell<Option<Sound>> = const { RefCell::new(None) };
    /// The chords and the key filter, which the switcher tells when it ends.
    static CHORDS: RefCell<Option<Rc<Chords>>> = const { RefCell::new(None) };
}

fn chords() -> Option<Rc<Chords>> {
    CHORDS.with(|chords| chords.borrow().clone())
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

/// The notifications plugin told its senders. Runs on the plugin's thread.
fn notifications_found(senders: Vec<Sender>) {
    if let Some(switcher) = active() {
        switcher.notifications_changed(senders);
    }
}

fn reduced_motion_env() -> bool {
    std::env::var("BINGUX_REDUCED_MOTION").is_ok_and(|value| value == "1")
}

/// Looks at the preferences file, and again each time the config may have changed ([`bingux_shell_host::follow::on_config_touched`]).
fn watch_prefs(
    g: Gnoblin,
    switcher: Rc<Switcher>,
    watch: Rc<RefCell<prefs::Watch>>,
    path: PathBuf,
) {
    let host = g.host().clone();
    let look = move || look_at_prefs(&g, &switcher, &watch, &path);
    look();
    if let Err(error) = bingux_shell_host::follow::on_config_touched(&host, look) {
        host.say(
            LogLevel::Warn,
            &format!("switcher: the settings file is not followed: {error}"),
        );
    }
}

fn look_at_prefs(
    g: &Gnoblin,
    switcher: &Rc<Switcher>,
    watch: &Rc<RefCell<prefs::Watch>>,
    path: &std::path::Path,
) {
    if let Some(text) = watch.borrow_mut().changed(path) {
        match prefs::parse(&text) {
            Ok(prefs) => {
                switcher.set_prefs(prefs);
                if let Some(chords) = chords() {
                    chords.set_enabled(prefs.enabled);
                }
            }
            Err(why) => g.host().say(
                LogLevel::Warn,
                &format!(
                    "switcher: keeping the previous settings, {} is invalid: {why}",
                    path.display()
                ),
            ),
        }
    }
}

/// The plugin: installs the switcher and its chords and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let poster = host.poster();
    let lookup_host = host.clone();
    let g = g.clone();
    let setup = g.clone();
    bingux_shell_host::on_shutdown(|| {
        // The chords stop taking keys, the meter is killed (if this plugin runs it) and the lookup thread ends with the switcher that
        // owns it.
        CHORDS.with(|chords| chords.borrow_mut().take());
        ACTIVE.with(|active| active.borrow_mut().take());
        SOUND.with(|sound| sound.borrow_mut().take());
    });
    bingux_shell_host::start(&setup, move |shell| {
        let handle = shell.handle();
        let waker = shell.waker();
        let apps = Rc::new(Apps::start(
            &lookup_host,
            move |run| {
                let _ = poster.post(move |_| run());
            },
            app_found,
        ));
        let badges = Rc::new(Badges::new());
        let desktop: Rc<dyn desktop::Desktop> = Rc::new(Live::new(&g));
        let wiring = Wiring {
            desktop,
            handle,
            waker,
            apps,
            badges,
            announce_end: Box::new(|| {
                if let Some(chords) = chords() {
                    chords.end();
                }
            }),
            panel: {
                let host = g.host().clone();
                Box::new(move |up| {
                    if up {
                        panels::opened(&host, PANEL);
                    } else {
                        panels::closed(&host, PANEL);
                    }
                })
            },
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
        // The sound of the cards' badges: from the plugin that owns the audio meter, else from a meter this plugin starts.
        SOUND.with(|slot| *slot.borrow_mut() = Some(Sound::start(g.host(), streams_found)));
        // The notification counts of the badges: the notifications plugin's export, asked for now and after each change it tells.
        bingux_shell_host::notifications::follow(g.host(), "switcher", |text| {
            notifications_found(badges::parse_senders(text));
        });
        match Chords::install(&g, &switcher, active) {
            Ok(installed) => {
                installed.set_enabled(switcher.prefs().enabled);
                CHORDS.with(|chords| *chords.borrow_mut() = Some(Rc::new(installed)));
            }
            Err(error) => g.host().say(
                LogLevel::Warn,
                &format!("switcher: the chords could not be installed: {error}"),
            ),
        }
        if let Err(error) = listen(&g, &switcher) {
            g.host().say(
                LogLevel::Warn,
                &format!("switcher: it could not listen to the compositor: {error}"),
            );
        }
    })
}

/// Everything the switcher hears: the windows and the preferences file.
fn listen(g: &Gnoblin, switcher: &Rc<Switcher>) -> gnoblin::Result<()> {
    let host = g.host();
    {
        // Another plugin's panel opened: the strip goes, as every popup does (`design/shell.md`, "Decisions").
        let switcher = Rc::clone(switcher);
        panels::listen(
            host,
            "switcher",
            |panel| panel == PANEL,
            move |_| switcher.close(),
        );
    }
    {
        let switcher = Rc::clone(switcher);
        host.on_node_destroyed("window", move |_, _| switcher.refresh())?;
    }
    // A window's application is looked up when the window comes or changes it, not when Alt+Tab asks: the strip then has its name
    // and icon at once (`WindowSwitcher.qml`'s `refresh` resolves the icons as windows change).
    {
        let switcher = Rc::clone(switcher);
        host.on_node_created("window", move |_, node| {
            switcher.prefetch_app(&node.get_text("app_id").unwrap_or_default())
        })?;
    }
    {
        let switcher = Rc::clone(switcher);
        host.on_class_property_changed("window", "app_id", move |_, node, _| {
            switcher.prefetch_app(&node.get_text("app_id").unwrap_or_default())
        })?;
    }
    switcher.prefetch();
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
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
