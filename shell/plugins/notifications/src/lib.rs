//! `notifications`: the notification server role, the toasts, and the history centre of the shell.
//!
//! ```kdl
//! notifications {
//!     path "/path/to/libbingux_shell_notifications.so"
//! }
//! ```
//!
//! The block takes no other key: the QML shell read no preference either. These are read once, as the QML shell reads them:
//!
//! | Variable                | Effect                                                              |
//! | ----------------------- | ------------------------------------------------------------------- |
//! | `BINGUX_REDUCED_MOTION` | `1`: cards appear, move and go at once                              |
//! | `XDG_STATE_HOME`        | Where `bingux/notifications/history.json` and its pictures are kept |
//!
//! The plugin serves `org.freedesktop.Notifications` through Gnoblin's `Notifications` service (so a reload of the plugin never
//! gives the name back), shows what arrives as toasts at the top right of the primary output, and keeps a history that the
//! bell of the top bar opens ([`hub`]). The rules are in [`model`]; what is drawn is `bingux_ui::desktop`'s notification card.
//!
//! # Talking to other plugins
//!
//! | Name                          | Kind   | Arguments                                                     |
//! | ----------------------------- | ------ | ------------------------------------------------------------- |
//! | `notifications::history`      | export | `toggle` (default), `open`, `close` or `status`               |
//! | `notifications::dnd`          | export | `on`, `off`, `toggle` or `status`                             |
//! | `bingux.panel.request`        | event in | `"notifications"`, `toggle`/`open`/`close`, then the bell's x, y, width, height and the output |
//! | `bingux.panel.opened`         | event in | the panel's name: another panel opened, so the history closes; `capture` hides the toasts and the history until `bingux.panel.closed` names it |
//! | `bingux.panel.opened/closed`  | event out | `"notifications"` when the history opened or closed          |
//! | `bingux.notifications.count`  | event out | the number of notifications held, for the bell's badge       |
//! | `bingux.notifications.archived` | event out | a toast went to the history, for the badge's echo          |
//! | `bingux.notifications.apps`   | export | none; the senders of the history as JSON (the dock's badges and menu cards, [`senders`]) |
//! | `bingux.notifications.changed` | event out | none; what `bingux.notifications.apps` would answer changed   |
//! | `bingux.notifications.dismiss` | export | a card's id; `ok`, or why not (the dock's close button on a card)           |
//! | `bingux.notifications.invoke` | export | a card's id and a button's key or `default`; `ok`, or why not                |

/// The history's name in `bingux.panel.*` events.
pub const PANEL: &str = "notifications";

pub mod apps;
pub mod clock;
pub mod hub;
pub mod model;
pub mod motion;
pub mod senders;
pub mod service;
pub mod view;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::Say;
use bingux_shell_host::dock_edge;
use bingux_shell_host::panels;
use bingux_shell_host::{Caps, Rect, Worker};
use bingux_ui::embed::Appearance;
use gnoblin::{Gnoblin, LockState, LogLevel, Val};

use crate::hub::{Hold, Hub, Out};

thread_local! {
    /// The plugin's hub: every native plugin shares one thread, but each library has its own thread-locals.
    static ACTIVE: RefCell<Option<Rc<Hub>>> = const { RefCell::new(None) };
    /// The thread that follows the do-not-disturb key: dropped when the generation retires.
    static DND: RefCell<Option<Worker>> = const { RefCell::new(None) };
}

/// The hub of this plugin, if it started.
pub fn active() -> Option<Rc<Hub>> {
    ACTIVE.with(|active| active.borrow().clone())
}

/// Where the history and its pictures are kept.
pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("bingux").join("notifications")
}

/// The plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let reduced = std::env::var("BINGUX_REDUCED_MOTION").is_ok_and(|v| v == "1");
    let mut appearance = Appearance::default();
    appearance.reduced_motion |= reduced;
    let live = service::Live::new(g, state_dir());
    // The desktop entries are read on a thread of their own, so that the first notification finds them.
    live.read_entries();
    let session = format!("{}-{}", std::process::id(), clock::now_ms());
    let hub = Hub::new(&session, live.clone(), appearance);
    ACTIVE.with(|active| *active.borrow_mut() = Some(Rc::clone(&hub)));
    bingux_shell_host::on_shutdown(|| {
        DND.with(|dnd| dnd.borrow_mut().take());
        ACTIVE.with(|active| active.borrow_mut().take());
        // A switch of Do Not Disturb just before the session ends is a `gsettings` child still being started by a thread that dies
        // with the process: it is made first. Nothing in flight, nothing to wait for.
        service::dnd::finish_within(bingux_shell_host::SHUTDOWN_WAIT);
    });
    let installing = Rc::clone(&hub);
    let (followed_live, followed_hub, followed_g) = (live.clone(), Rc::clone(&hub), g.clone());
    bingux_shell_host::start(g, move |shell| {
        let caps = Caps::read(shell.stage());
        installing.install(shell.handle(), shell.waker(), &caps);
        let (live, hub) = (Rc::clone(&followed_live), Rc::clone(&followed_hub));
        if let Err(error) = bingux_shell_host::inset::follow(
            &followed_g,
            shell.handle(),
            move |connector, insets| {
                live.set_insets(connector, insets);
                hub.insets_changed();
            },
        ) {
            followed_g.host().say(
                LogLevel::Warn,
                &format!("notifications: the sidebar's insets are not followed: {error}"),
            );
        }
    })?;
    let outputs_changed: Rc<dyn Fn()> = Rc::new(|| {
        if let Some(hub) = active() {
            hub.outputs_changed(Instant::now());
        }
    });
    if let Err(error) = bingux_shell_host::on_outputs_change(&host, &outputs_changed) {
        host.say(
            LogLevel::Warn,
            &format!("notifications: the outputs are not followed, so a toast waits for the next one to be placed: {error}"),
        );
    }
    if let Ok(text) = std::fs::read_to_string(state_dir().join("history.json")) {
        hub.restore(&text);
    }
    if let Err(error) = service::attach(g, &live, &hub) {
        host.say(
            LogLevel::Warn,
            &format!("notifications: the notification service is not available: {error}"),
        );
    }
    dock_edge::follow(&host, "notifications", move |edge| {
        if let Some(hub) = active() {
            hub.follow_dock(&edge);
        }
    });
    if let Err(error) = live.watch_away() {
        host.say(
            LogLevel::Warn,
            &format!("notifications: idle time is not available, so nothing stays on screen while you are away: {error}"),
        );
    }
    if let Err(error) = follow_lock(g) {
        host.say(
            LogLevel::Warn,
            &format!(
                "notifications: the session's lock is not followed, so toasts show over it: {error}"
            ),
        );
    }
    exports(g)?;
    DND.with(|dnd| *dnd.borrow_mut() = service::dnd::watch(g));
    Ok(())
}

/// Puts the cards away while the session is anything but `unlocked` (covering, locked or failed safe), and brings them back
/// when it is unlocked. `status().lock_state` is absent when the session has no lock, which counts as unlocked.
fn follow_lock(g: &Gnoblin) -> gnoblin::Result<()> {
    let session = g.session()?;
    let tell = |state: Option<LockState>| {
        if let Some(hub) = active() {
            hub.set_suspended(Hold::Lock, state.is_some_and(|s| s != LockState::Unlocked));
        }
    };
    tell(
        session
            .status()
            .ok()
            .flatten()
            .and_then(|status| status.lock_state),
    );
    session
        .on_lock_state_changed(move |_, _, state, _| tell(Some(state)))?
        .keep();
    Ok(())
}

fn arg_text(args: &[Val], at: usize) -> String {
    match args.get(at) {
        Some(Val::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

/// The card a call names: its id as a number, or as the text of one.
fn arg_card(args: &[Val], at: usize) -> Option<i64> {
    match args.get(at) {
        Some(Val::Int(id)) => Some(*id),
        Some(Val::Text(text)) => text.trim().parse().ok(),
        _ => None,
    }
}

fn status(hub: &Hub) -> String {
    format!(
        "{{\"count\":{},\"open\":{},\"doNotDisturb\":{},\"suspended\":{}}}",
        hub.count(),
        hub.history_open(),
        hub.do_not_disturb(),
        hub.suspended()
    )
}

fn exports(g: &Gnoblin) -> gnoblin::Result<()> {
    g.host().export("notifications::history", move |args| {
        let Some(hub) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        let now = Instant::now();
        match arg_text(args, 0).as_str() {
            "" | "toggle" => hub.toggle_history(now),
            "open" => hub.open_history(now),
            "close" => hub.close_history(now),
            "status" => {}
            other => {
                return Ok(Val::Text(format!(
                    "unknown action {other}: use toggle, open, close or status"
                )));
            }
        }
        Ok(Val::Text(status(&hub)))
    })?;
    g.host().export("notifications::dnd", move |args| {
        let Some(hub) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        let wanted = match arg_text(args, 0).as_str() {
            "on" => Some(true),
            "off" => Some(false),
            "toggle" | "" => Some(!hub.do_not_disturb()),
            _ => None,
        };
        if let Some(on) = wanted {
            service::dnd::write(!on);
            hub.set_do_not_disturb(on, Instant::now());
        }
        Ok(Val::Text(status(&hub)))
    })?;
    g.host().export("notifications::list", move |_| {
        Ok(Val::Text(
            active().map_or_else(|| senders::list(&[]), |hub| hub.list()),
        ))
    })?;
    g.host().export("notifications::clear", move |_| {
        let Some(hub) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        hub.dismiss_all(Instant::now());
        Ok(Val::Text(status(&hub)))
    })?;
    g.host().export(senders::EXPORT, move |_| {
        Ok(Val::Text(active().map_or_else(
            || senders::answer(&[], &|_| false),
            |hub| hub.senders(),
        )))
    })?;
    g.host().export(senders::DISMISS, move |args| {
        let Some(hub) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        let Some(id) = arg_card(args, 0) else {
            return Ok(Val::Text(
                "no card: the first argument is a card's id".to_owned(),
            ));
        };
        Ok(Val::Text(if hub.dismiss_card(id, Instant::now()) {
            "ok".to_owned()
        } else {
            format!("no card {id}")
        }))
    })?;
    g.host().export(senders::INVOKE, move |args| {
        let Some(hub) = active() else {
            return Ok(Val::Text("not running".to_owned()));
        };
        let Some(id) = arg_card(args, 0) else {
            return Ok(Val::Text(
                "no card: the first argument is a card's id".to_owned(),
            ));
        };
        let action = arg_text(args, 1);
        if action.is_empty() {
            return Ok(Val::Text(
                "no action: the second argument is a button's key, or default".to_owned(),
            ));
        }
        Ok(Val::Text(if hub.invoke_card(id, &action, Instant::now()) {
            "ok".to_owned()
        } else {
            format!("card {id} cannot do {action}")
        }))
    })?;
    // A dock that asked before the export existed got no answer and waits for this.
    if let Err(error) = g.host().emit_event(senders::CHANGED, &[]) {
        g.host().say(
            LogLevel::Warn,
            &format!(
                "notifications: the first change of the senders could not be announced: {error}"
            ),
        );
    }
    g.host().on_event(panels::REQUEST, move |args| {
        if arg_text(args, 0) != PANEL {
            return Ok(());
        }
        let Some(hub) = active() else {
            return Ok(());
        };
        let now = Instant::now();
        match arg_text(args, 1).as_str() {
            "open" => hub.open_history(now),
            "close" => hub.close_history(now),
            _ => hub.toggle_history(now),
        }
        Ok(())
    })?;
    panels::follow(g.host(), "notifications", panels::CAPTURE_PANEL, |opened| {
        if let Some(hub) = active() {
            hub.set_suspended(Hold::Capture, opened);
        }
    });
    panels::listen(
        g.host(),
        "notifications",
        |panel| panel == PANEL,
        |_| {
            if let Some(hub) = active() {
                hub.close_history(Instant::now());
            }
        },
    );
    Ok(())
}

/// `Rect` of a primary output for the hub, as the host sees it.
pub fn primary(g: &Gnoblin) -> Option<Rect> {
    let outputs = g.host().outputs().ok()?;
    let output = outputs
        .iter()
        .find(|o| o.get_bool("primary").unwrap_or(false))
        .or_else(|| outputs.first())?;
    Some(Rect::new(
        output.get_f64("x").unwrap_or(0.0),
        output.get_f64("y").unwrap_or(0.0),
        output.get_f64("width").unwrap_or(0.0),
        output.get_f64("height").unwrap_or(0.0),
    ))
}

/// The messages the hub sends other plugins.
pub fn emit(g: &gnoblin::Host, out: &Out) {
    let result = match out {
        Out::Count(count) => g.emit_event(
            "bingux.notifications.count",
            &[Val::Int(i64::try_from(*count).unwrap_or(0))],
        ),
        Out::Archived => g.emit_event("bingux.notifications.archived", &[]),
        Out::History(true) => {
            panels::opened(g, PANEL);
            Ok(())
        }
        Out::History(false) => {
            panels::closed(g, PANEL);
            Ok(())
        }
        Out::DoNotDisturb(_) => Ok(()),
        Out::SendersChanged => g.emit_event(senders::CHANGED, &[]),
    };
    if let Err(error) = result {
        g.say(
            LogLevel::Warn,
            &format!("notifications: an event could not be sent: {error}"),
        );
    }
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
