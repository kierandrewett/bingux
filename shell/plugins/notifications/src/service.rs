//! The plugin's side of the world: Gnoblin's notification service, the timer, the history file, and Do Not Disturb.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Instant;

use bingux_shell_host::Say;
use bingux_shell_host::{Rect, Worker};
use gnoblin::objects::Client;
use gnoblin::services::notifications::{
    CloseReason, Notification, Notifications, ServerOptions, Urgency as ServiceUrgency,
};
use gnoblin::services::prelude::ObjectsServicesExt as _;
use gnoblin::{
    Gnoblin, Host, IdleListener, IdleListenerHandlers, IdleWatch, LogLevel, Poster, Subscription,
};

use crate::apps::{Catalogue, Identity, plain};
use crate::clock::now_ms;
use crate::hub::{Backend, Hub, Out};
use crate::model::{Action, Entry, Incoming, Urgency};

/// How long the user must have given no input before they count as away (`SessionActivity.idleThresholdMs`).
const AWAY_MS: f64 = 120_000.0;

thread_local! {
    /// The plugin's `Live`, for what a thread posts back: every native plugin shares one thread, but each library has its own
    /// thread-locals.
    static LIVE: RefCell<Weak<Live>> = const { RefCell::new(Weak::new()) };
}

/// What the hub asks of Gnoblin.
pub struct Live {
    gnoblin: Gnoblin,
    host: Host,
    poster: Poster,
    state: PathBuf,
    held: RefCell<HashMap<u32, Notification>>,
    timer: RefCell<Option<Subscription>>,
    apps: RefCell<Catalogue>,
    /// The thread that is reading the desktop entries, dropped (told to stop, not waited for) when the plugin retires.
    reading: RefCell<Option<Worker>>,
    /// The watch for the user being away and the listener it tells, kept for as long as the plugin runs.
    away: RefCell<Option<(IdleWatch, IdleListener)>>,
    /// The claim of the notification name was refused because the agent was not on the session bus yet.
    waiting: Cell<bool>,
    /// What a sidebar covers of each output, by connector (`bingux.sidebar.inset`).
    insets: RefCell<HashMap<String, bingux_shell_host::Insets>>,
}

impl Live {
    /// A sidebar covers `insets` of the output `connector` now.
    pub fn set_insets(&self, connector: &str, insets: bingux_shell_host::Insets) {
        self.insets
            .borrow_mut()
            .insert(connector.to_owned(), insets);
    }

    pub fn new(g: &Gnoblin, state: PathBuf) -> Rc<Self> {
        let live = Rc::new(Self {
            gnoblin: g.clone(),
            host: g.host().clone(),
            poster: g.host().poster(),
            state,
            held: RefCell::new(HashMap::new()),
            timer: RefCell::new(None),
            apps: RefCell::new(Catalogue::default()),
            reading: RefCell::new(None),
            away: RefCell::new(None),
            waiting: Cell::new(false),
            insets: RefCell::new(HashMap::new()),
        });
        LIVE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&live));
        live
    }

    fn warn(&self, text: &str) {
        self.host
            .say(LogLevel::Warn, &format!("notifications: {text}"));
    }

    /// Tells the hub when the user has had no input for two minutes and when they are back, so that what arrives while they
    /// are away stays on screen.
    ///
    /// # Errors
    ///
    /// The compositor refused the watch.
    pub fn watch_away(&self) -> gnoblin::Result<()> {
        let tell = |away: bool| {
            move |_: &Gnoblin, _: IdleWatch| {
                if let Some(hub) = crate::active() {
                    hub.set_away(away);
                }
                Ok(())
            }
        };
        let objects = self.gnoblin.objects()?;
        let listener = IdleListenerHandlers {
            on_idle: Some(Box::new(tell(true))),
            on_resume: Some(Box::new(tell(false))),
            ..Default::default()
        }
        .implement(&objects)?;
        let watch = self.gnoblin.idle()?.watch_with(AWAY_MS, &listener)?;
        if watch.is_idle().unwrap_or(false)
            && let Some(hub) = crate::active()
        {
            hub.set_away(true);
        }
        *self.away.borrow_mut() = Some((watch, listener));
        Ok(())
    }

    /// Who the notification of `entry` is from, among the desktop entries read so far; a lookup never waits for the disk. One that
    /// finds nothing, or finds entries gone stale, starts a read ([`read_entries`](Self::read_entries)) whose result a later lookup
    /// uses.
    fn identity(&self, entry: &Entry) -> Identity {
        let identity = self
            .apps
            .borrow()
            .identify(&entry.desktop_entry, &entry.app_name);
        if self.apps.borrow().wants_read(identity.app.is_none()) {
            self.read_entries();
        }
        identity
    }

    /// Reads the desktop entries on a thread of its own, unless one is reading already: the plugin thread serves every plugin and a
    /// read waits for the disk a file at a time. The thread posts what it found back, and [`entries_read`](Self::entries_read)
    /// takes it.
    pub fn read_entries(&self) {
        let mut reading = self.reading.borrow_mut();
        if reading.as_ref().is_some_and(|worker| !worker.is_finished()) {
            return;
        }
        let poster = self.poster;
        *reading = Worker::spawn(
            "notifications-apps",
            || {},
            move |_| {
                let apps = crate::apps::read_entries();
                let _ = poster.post(move |_| {
                    if let Some(live) = LIVE.with(|live| live.borrow().upgrade()) {
                        live.entries_read(apps);
                    }
                });
            },
        )
        .ok();
    }

    /// The desktop entries a read found, on the plugin thread.
    fn entries_read(&self, apps: Vec<crate::apps::App>) {
        self.apps.borrow_mut().replace(apps);
        self.reading.borrow_mut().take();
    }

    /// A window of the application: the focused one if several are open (`activationTarget`).
    fn window_of(&self, identity: &Identity) -> Option<Client> {
        if identity.window_ids.is_empty() {
            return None;
        }
        let clients = self.gnoblin.clients().ok()?.to_list().ok()?;
        let mut found: Option<Client> = None;
        for client in clients {
            let id = plain(&client.app_id().unwrap_or_default());
            if !identity.window_ids.contains(&id) {
                continue;
            }
            if client.focused().unwrap_or(false) {
                return Some(client);
            }
            found.get_or_insert(client);
        }
        found
    }
}

impl Backend for Live {
    fn invoke(&self, id: u32, action: &str) {
        let Some(notification) = self.held.borrow().get(&id).cloned() else {
            return;
        };
        let key = action.to_owned();
        let poster = self.poster;
        match notification.invoke(&key) {
            Ok(operation) => {
                let _ = operation.catch(move |g, error, code| {
                    g.note(&format!("notifications: {key}: {code}: {error}"));
                    let _ = &poster;
                    Ok(())
                });
            }
            Err(error) => self.warn(&format!("an action could not be sent: {error}")),
        }
    }

    fn dismiss(&self, id: u32) {
        let Some(notification) = self.held.borrow().get(&id).cloned() else {
            return;
        };
        if let Ok(operation) = notification.dismiss() {
            let _ = operation.catch(|_, _, _| Ok(()));
        }
    }

    fn persist(&self, text: String) {
        let dir = self.state.clone();
        let _ = std::fs::create_dir_all(&dir);
        let tmp = dir.join("history.json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("history.json"));
        }
    }

    fn out(&self, out: Out) {
        let _ = self
            .poster
            .post(move |g| bingux_shell_host::watch(g, "emit", || crate::emit(g, &out)));
    }

    fn output(&self) -> Option<Rect> {
        let outputs = self.host.outputs().ok()?;
        let output = outputs
            .iter()
            .find(|o| o.get_bool("primary").unwrap_or(false))
            .or_else(|| outputs.first())?;
        let rect = Rect::new(
            output.get_f64("x").unwrap_or(0.0),
            output.get_f64("y").unwrap_or(0.0),
            output.get_f64("width").unwrap_or(0.0),
            output.get_f64("height").unwrap_or(0.0),
        );
        // The toasts keep to what a sidebar leaves of the output (`NotificationSurface.qml:78-87`).
        let covered = output
            .get_text("connector")
            .ok()
            .and_then(|connector| self.insets.borrow().get(&connector).copied())
            .unwrap_or_default();
        let rect = covered.area(rect);
        (rect.width > 0.0).then_some(rect)
    }

    fn wake_at(&self, at: Option<Instant>) {
        if let Some(previous) = self.timer.borrow_mut().take() {
            let _ = previous.unsubscribe();
        }
        let Some(at) = at else {
            return;
        };
        let wait = at.saturating_duration_since(Instant::now());
        let ms = u32::try_from(wait.as_millis().saturating_add(1))
            .unwrap_or(u32::MAX)
            .max(1);
        match self.host.after(ms, |_| {
            if let Some(hub) = crate::active() {
                hub.advance(Instant::now());
            }
        }) {
            Ok(subscription) => *self.timer.borrow_mut() = Some(subscription),
            Err(error) => self.warn(&format!("the timer could not be armed: {error}")),
        }
    }

    fn can_activate(&self, entry: &Entry) -> bool {
        let identity = self.identity(entry);
        identity.app.is_some() || self.window_of(&identity).is_some()
    }

    fn raise(&self, entry: &Entry) -> bool {
        let identity = self.identity(entry);
        let Some(window) = self.window_of(&identity) else {
            return false;
        };
        if let Err(error) = window.focus().and_then(|()| window.raise()) {
            self.warn(&format!("a window could not be raised: {error}"));
        }
        true
    }

    fn launch(&self, entry: &Entry) -> bool {
        let Some(app) = self.identity(entry).app else {
            return false;
        };
        // Launch feedback: the dock and the compositor know an application is starting.
        if let Ok(launches) = self.gnoblin.launches() {
            let _ = launches.begin(
                &format!("notification-{}", entry.key),
                &format!("{}.desktop", app.id),
            );
        }
        let name = app.name.clone();
        let poster = self.poster;
        let started = self
            .host
            .command("gio")
            .args(["launch", &app.path.to_string_lossy()])
            .on_exit(move |host, exit| {
                if let Some(why) = launch_failure(exit.code, &exit.stderr) {
                    host.say(
                        LogLevel::Warn,
                        &format!("notifications: {name} could not be started: {why}"),
                    );
                    tell_of_failure(poster, &name, why);
                }
            })
            .stderr(gnoblin::process::Stream::Capture)
            .spawn();
        if let Err(error) = &started {
            self.warn(&format!("{} could not be started: {error}", app.name));
        }
        started.is_ok()
    }
}

/// The reason a launch failed, from how `gio launch` ended: `None` when it ended well (exit code 0), else what it said on its error
/// stream, trimmed. A launch that was killed has no exit code and counts as failed.
fn launch_failure(code: Option<i32>, stderr: &str) -> Option<&str> {
    (code != Some(0)).then(|| stderr.trim())
}

/// What `launch-application.py --notify-errors` says of a launch that failed (`report_failure`, `:92-110`): "Could not open
/// <name>", the reason (at most 1000 characters) as the body, from "Bingux", with the error icon and the server's own timeout.
/// The QML's notice has no button; the failure badge and the retry are on the dock's tile.
pub fn failure_notice(name: &str, message: &str) -> bingux_ui::platform::notify::Notification {
    bingux_ui::platform::notify::Notification::new(format!("Could not open {name}"))
        .body(message.chars().take(1000).collect::<String>())
        .app_name("Bingux")
        .icon("dialog-error")
}

/// Posts [`failure_notice`] on the bus from a thread of its own: a call to the bus waits for the answer, and the plugin thread
/// never waits.
fn tell_of_failure(poster: Poster, name: &str, message: &str) {
    let notice = failure_notice(name, message);
    let spawned = std::thread::Builder::new()
        .name("notifications-failed-launch".to_owned())
        .spawn(move || {
            if let Err(error) = bingux_ui::platform::notify::send(&notice) {
                poster.log_at(
                    LogLevel::Warn,
                    &format!("notifications: the failed launch was not announced: {error}"),
                );
            }
        });
    if let Err(error) = spawned {
        poster.log_at(
            LogLevel::Warn,
            &format!("notifications: the failed launch could not be announced: {error}"),
        );
    }
}

fn incoming(live: &Live, notification: &Notification) -> Incoming {
    let text = |value: gnoblin::Result<String>| value.unwrap_or_default();
    let id = u32::try_from(notification.id().unwrap_or(0)).unwrap_or(0);
    let image = if notification.has_image().unwrap_or(false) {
        notification
            .image()
            .ok()
            .and_then(|bytes| save_image(&live.state, id, bytes.0))
    } else {
        None
    };
    Incoming {
        id,
        app_name: text(notification.app_name()),
        desktop_entry: text(notification.desktop_entry()),
        app_icon: text(notification.app_icon()),
        summary: text(notification.summary()),
        body: text(notification.body()),
        urgency: match notification.urgency() {
            Ok(ServiceUrgency::Low) => Urgency::Low,
            Ok(ServiceUrgency::Critical) => Urgency::Critical,
            _ => Urgency::Normal,
        },
        actions: notification
            .actions()
            .unwrap_or_default()
            .into_iter()
            .map(|a| Action {
                key: a.key,
                label: a.label,
            })
            .collect(),
        image,
        expire_ms: notification.expire_ms().map_or(-1, |ms| ms as i64),
    }
}

/// Keeps a notification's picture in a file the card can read.
fn save_image(state: &std::path::Path, id: u32, bytes: impl AsRef<[u8]>) -> Option<PathBuf> {
    let bytes = bytes.as_ref();
    if bytes.is_empty() {
        return None;
    }
    let dir = state.join("images");
    std::fs::create_dir_all(&dir).ok()?;
    let extension = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else {
        "jpg"
    };
    let path = dir.join(format!("{}-{id}.{extension}", now_ms()));
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

/// Whether a refusal of `serve` is only for now: `unavailable`, the notification agent is not on the session bus yet. The agent
/// belongs to the services role, which starts with the session and can be later than a plugin, and Gnoblin does not make a
/// refused claim again. Its schema says `serve` fails with `unavailable` "while the agent is not on the session bus" and that the
/// client "reads it again as soon as it appears"; the service tells that as the change event of `available`
/// (`on_available_changed`; `docs/services/overview.md`, "When a service cannot read": "It starts reading when the system service
/// appears, and tells that like any other change"). The claim is made again on that event, not on a timer. Every other refusal
/// (`busy`, `denied`) is final.
fn agent_is_missing(code: &str) -> bool {
    code == "unavailable"
}

/// Claims the notification name. When the agent is not on the bus yet the claim is made again when the service says it is.
fn serve(live: &Rc<Live>) -> gnoblin::Result<()> {
    let notifications = Notifications::get(&live.gnoblin.objects()?.services()?)?;
    let options = ServerOptions {
        actions: Some(true),
        icon_static: Some(true),
        persistence: Some(true),
        ..ServerOptions::default()
    };
    let refused = Rc::clone(live);
    notifications
        .serve_with(&options)?
        .catch(move |g, error, code| {
            g.note(&format!("notifications: not serving ({code}): {error}"));
            refused.waiting.set(agent_is_missing(&code.to_string()));
            // The agent may have come between the refusal and now.
            claim_if_waiting(&refused);
            Ok(())
        })?;
    Ok(())
}

/// Whether the service has the notification agent on the session bus now.
fn agent_is_there(live: &Live) -> bool {
    let read = || -> gnoblin::Result<bool> {
        let notifications = Notifications::get(&live.gnoblin.objects()?.services()?)?;
        notifications.available()
    };
    read().unwrap_or(false)
}

/// Makes the claim again if the last one was refused because the agent was missing and the service has it now.
fn claim_if_waiting(live: &Rc<Live>) {
    if live.waiting.get() && agent_is_there(live) {
        live.waiting.set(false);
        if let Err(error) = serve(live) {
            live.warn(&format!(
                "the notification name could not be claimed: {error}"
            ));
        }
    }
}

/// Serves the notification name and feeds the hub.
///
/// # Errors
///
/// The service could not be reached.
pub fn attach(g: &Gnoblin, live: &Rc<Live>, hub: &Rc<Hub>) -> gnoblin::Result<()> {
    let notifications = Notifications::get(&g.objects()?.services()?)?;
    serve(live)?;
    {
        let live = Rc::clone(live);
        notifications
            .on_available_changed(move |_, available| {
                if available {
                    claim_if_waiting(&live);
                }
            })?
            .keep();
    }
    let added = {
        let (live, hub) = (Rc::clone(live), Rc::clone(hub));
        move |notification: &Notification| {
            let incoming = incoming(&live, notification);
            live.held
                .borrow_mut()
                .insert(incoming.id, notification.clone());
            hub.received(incoming, now_ms(), Instant::now());
        }
    };
    for notification in notifications.open()? {
        added(&notification);
    }
    let on_added = added.clone();
    notifications
        .on_added(move |_, notification| on_added(&notification))?
        .keep();
    notifications
        .on_replaced(move |_, notification| added(&notification))?
        .keep();
    let (live, hub) = (Rc::clone(live), Rc::clone(hub));
    notifications
        .on_closed(move |_, notification, reason| {
            let id = u32::try_from(notification.id().unwrap_or(0)).unwrap_or(0);
            live.held.borrow_mut().remove(&id);
            hub.closed(id, reason == CloseReason::Expired, Instant::now());
        })?
        .keep();
    Ok(())
}

/// Do Not Disturb is `org.gnome.desktop.notifications show-banners`, inverted.
pub mod dnd {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, LazyLock, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use bingux_shell_host::{Pending, Worker};
    use gnoblin::Gnoblin;

    const SCHEMA: &str = "org.gnome.desktop.notifications";
    const KEY: &str = "show-banners";

    /// The writes of the key that are still being made. The thread that makes one dies with the process, and the session's end
    /// ends the process as soon as the plugin thread has returned, so the plugin's shutdown hook waits for these ([`finish_within`]).
    static WRITES: LazyLock<Pending> = LazyLock::new(Pending::default);

    /// Writes the key: banners are shown when Do Not Disturb is off. `gsettings` is a child process, and the caller is a callback of
    /// the plugin thread, which every plugin shares: a thread of its own waits for the child, and the call returns at once.
    pub fn write(banners: bool) {
        write_with("gsettings", banners);
    }

    /// Waits up to `within` until every write of the key that was started has ended; answers whether it has. For the plugin's
    /// shutdown hook: it returns at once when no write is running.
    pub fn finish_within(within: Duration) -> bool {
        WRITES.finished_within(within)
    }

    /// [`write`] with the program to run, so that a test can hand it one that is slow.
    pub(super) fn write_with(program: impl Into<String>, banners: bool) {
        write_counted(&WRITES, program, banners);
    }

    /// [`write_with`] counting the write in `writes`.
    pub(super) fn write_counted(writes: &Pending, program: impl Into<String>, banners: bool) {
        let program = program.into();
        // Counted here, on the caller's thread, before the thread exists: a wait that starts right after sees it.
        let started = writes.begin();
        let _ = std::thread::Builder::new()
            .name("notifications-dnd-write".to_owned())
            .spawn(move || {
                let _ = Command::new(program)
                    .args(["set", SCHEMA, KEY, if banners { "true" } else { "false" }])
                    .status();
                drop(started);
            });
    }

    fn parse(text: &str) -> Option<bool> {
        match text.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// Reads the key now and follows it: `gsettings monitor` prints a line when it changes, so nothing polls. The [`Worker`] it
    /// answers kills the monitor and ends the thread when it is dropped.
    pub fn watch(g: &Gnoblin) -> Option<Worker> {
        let poster = g.host().poster();
        let monitor: Arc<Mutex<Option<Child>>> = Arc::default();
        let killer = Arc::clone(&monitor);
        let spawned = Worker::spawn(
            "notifications-dnd",
            move || {
                if let Some(child) = killer
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_mut()
                {
                    let _ = child.kill();
                }
            },
            move |stop| {
                let tell = |banners: bool| {
                    let _ = poster.post(move |g| {
                        bingux_shell_host::watch(g, "do-not-disturb", || {
                            if let Some(hub) = crate::active() {
                                hub.set_do_not_disturb(!banners, Instant::now());
                            }
                        });
                    });
                };
                if let Ok(out) = Command::new("gsettings")
                    .args(["get", SCHEMA, KEY])
                    .output()
                    && let Some(banners) = parse(&String::from_utf8_lossy(&out.stdout))
                {
                    tell(banners);
                }
                let Ok(mut child) = Command::new("gsettings")
                    .args(["monitor", SCHEMA, KEY])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                else {
                    return;
                };
                let Some(stdout) = child.stdout.take() else {
                    return;
                };
                {
                    let mut slot = monitor.lock().unwrap_or_else(PoisonError::into_inner);
                    if stop.is_set() {
                        let _ = child.kill();
                    }
                    *slot = Some(child);
                }
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some((_, value)) = line.rsplit_once(": ")
                        && let Some(banners) = parse(value)
                    {
                        tell(banners);
                    }
                }
                let ended = monitor
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(mut ended) = ended {
                    let _ = ended.wait();
                }
            },
        );
        spawned.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::{agent_is_missing, dnd, failure_notice, launch_failure};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    #[test]
    fn a_failed_launch_says_could_not_open_with_the_reason_cut_at_a_thousand_characters() {
        // `launch-application.py:92-110`.
        let long = "é".repeat(1500);
        let notice = failure_notice("Files", &long);
        let expected = bingux_ui::platform::notify::Notification::new("Could not open Files")
            .body("é".repeat(1000))
            .app_name("Bingux")
            .icon("dialog-error");
        assert_eq!(notice, expected);
    }

    #[test]
    fn only_a_launch_that_did_not_end_well_is_a_failure_and_its_reason_is_what_it_said() {
        assert_eq!(launch_failure(Some(0), "a warning on a good launch"), None);
        assert_eq!(
            launch_failure(Some(1), "  Failed to launch: no such file \n"),
            Some("Failed to launch: no such file")
        );
        assert_eq!(
            launch_failure(None, ""),
            Some(""),
            "killed, with no code and nothing said"
        );
    }

    /// A stand-in for `gsettings` in `dir` that waits a second, then writes its arguments to `done`.
    ///
    /// A child process writes the script, not this one. Tests run on threads of one process, and a thread that forks while
    /// this process still holds the script open for writing gives its child a copy of that descriptor: running the script
    /// then fails with "text file busy" until the child has called exec, and the write is never made.
    fn slow_gsettings(dir: &Path, done: &Path) -> PathBuf {
        let program = dir.join("slow-gsettings");
        let mut writer = Command::new("sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(&program)
            .stdin(Stdio::piped())
            .spawn()
            .expect("sh");
        writer
            .stdin
            .take()
            .expect("its input")
            .write_all(
                format!("#!/bin/sh\nsleep 1\necho \"$@\" > '{}'\n", done.display()).as_bytes(),
            )
            .expect("the script");
        assert!(
            writer.wait().expect("sh ends").success(),
            "the script was written"
        );
        program
    }

    #[test]
    fn the_name_is_claimed_again_only_for_a_refusal_that_is_for_now() {
        assert!(agent_is_missing("unavailable"));
        for final_refusal in ["busy", "denied", "invalid_argument", "timed_out", ""] {
            assert!(!agent_is_missing(final_refusal), "{final_refusal}");
        }
    }

    /// The write of the key is a child process; a callback that asks for it returns before the child ends.
    #[test]
    fn writing_do_not_disturb_returns_before_the_program_ends() {
        let dir = tempfile::tempdir().expect("a directory");
        let done = dir.path().join("done");
        let program = slow_gsettings(dir.path(), &done);
        let began = std::time::Instant::now();
        dnd::write_with(program.display().to_string(), false);
        assert!(
            began.elapsed() < std::time::Duration::from_millis(400),
            "the call waited for the program: {:?}",
            began.elapsed()
        );
        assert!(!done.exists(), "the program was still running");
        for _ in 0..100 {
            if done.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let said =
            std::fs::read_to_string(&done).expect("the program ran and wrote what it was given");
        assert_eq!(
            said.trim(),
            "set org.gnome.desktop.notifications show-banners false"
        );
    }

    /// The session's end waits for a write still being made, once, and for no longer than the bound: the program has made its file when
    /// the wait returns, and a program that is still going when the bound is over is left.
    #[test]
    fn the_shutdown_waits_for_a_write_of_the_key_that_is_still_being_made() {
        use bingux_shell_host::Pending;
        let dir = tempfile::tempdir().expect("a directory");
        let done = dir.path().join("done");
        let program = slow_gsettings(dir.path(), &done);
        let writes = Pending::default();
        assert!(
            writes.finished_within(std::time::Duration::from_secs(30)),
            "nothing in flight, nothing to wait for"
        );

        dnd::write_counted(&writes, program.display().to_string(), true);
        assert!(!done.exists(), "the program is still running");
        assert!(
            !writes.finished_within(std::time::Duration::from_millis(50)),
            "a write still going when the bound is over is not waited for"
        );
        assert!(
            writes.finished_within(std::time::Duration::from_secs(60)),
            "the write ended within the bound"
        );
        let said = std::fs::read_to_string(&done).expect("the program had made its file by then");
        assert_eq!(
            said.trim(),
            "set org.gnome.desktop.notifications show-banners true"
        );
    }
}
