//! The plugin's side of the world: Gnoblin's notification service, the timer, the history file, and Do Not Disturb.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::Rect;
use gnoblin::services::notifications::{
    CloseReason, Notification, Notifications, ServerOptions, Urgency as ServiceUrgency,
};
use gnoblin::services::prelude::ObjectsServicesExt as _;
use gnoblin::{Gnoblin, Host, LogLevel, Poster, Subscription};

use crate::clock::now_ms;
use crate::hub::{Backend, Hub, Out};
use crate::model::{Action, Incoming, Urgency};

/// What the hub asks of Gnoblin.
pub struct Live {
    host: Host,
    poster: Poster,
    state: PathBuf,
    held: RefCell<HashMap<u32, Notification>>,
    timer: RefCell<Option<Subscription>>,
}

impl Live {
    pub fn new(g: &Gnoblin, state: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            host: g.host().clone(),
            poster: g.host().poster(),
            state,
            held: RefCell::new(HashMap::new()),
            timer: RefCell::new(None),
        })
    }

    fn warn(&self, text: &str) {
        self.host
            .log_at(LogLevel::Warn, &format!("notifications: {text}"));
    }
}

impl Backend for Live {
    fn invoke(&self, id: u32, action: &str) {
        let Some(notification) = self.held.borrow().get(&id).cloned() else {
            return;
        };
        let key = action.to_owned();
        let poster = self.poster.clone();
        match notification.invoke(&key) {
            Ok(operation) => {
                let _ = operation.catch(move |g, error, code| {
                    g.log(&format!("notifications: {key}: {code}: {error}"));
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
        let _ = self.poster.post(move |g| crate::emit(g, &out));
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

/// Serves the notification name and feeds the hub.
///
/// # Errors
///
/// The service could not be reached.
pub fn attach(g: &Gnoblin, live: &Rc<Live>, hub: &Rc<Hub>) -> gnoblin::Result<()> {
    let notifications = Notifications::get(&g.objects()?.services()?)?;
    let options = ServerOptions {
        actions: Some(true),
        icon_static: Some(true),
        persistence: Some(true),
        ..ServerOptions::default()
    };
    notifications
        .serve_with(&options)?
        .catch(|g, error, code| {
            g.log(&format!("notifications: not serving ({code}): {error}"));
            Ok(())
        })?;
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
            hub.closed(id, reason == CloseReason::Closed, Instant::now());
        })?
        .keep();
    Ok(())
}

/// Do Not Disturb is `org.gnome.desktop.notifications show-banners`, inverted.
pub mod dnd {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use gnoblin::Gnoblin;

    const SCHEMA: &str = "org.gnome.desktop.notifications";
    const KEY: &str = "show-banners";

    /// Writes the key: banners are shown when Do Not Disturb is off.
    pub fn write(banners: bool) {
        let _ = Command::new("gsettings")
            .args(["set", SCHEMA, KEY, if banners { "true" } else { "false" }])
            .status();
    }

    fn parse(text: &str) -> Option<bool> {
        match text.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// Reads the key now and follows it: `gsettings monitor` prints a line when it changes, so nothing polls.
    pub fn watch(g: &Gnoblin) {
        let poster = g.host().poster();
        let _ = std::thread::Builder::new()
            .name("notifications-dnd".to_owned())
            .spawn(move || {
                let tell = |banners: bool| {
                    let _ = poster.post(move |_| {
                        if let Some(hub) = crate::active() {
                            hub.set_do_not_disturb(!banners, Instant::now());
                        }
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
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some((_, value)) = line.rsplit_once(": ")
                        && let Some(banners) = parse(value)
                    {
                        tell(banners);
                    }
                }
            });
    }
}
