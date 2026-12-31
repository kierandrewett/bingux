//! The dock's hands in a running session: the compositor's windows, the programs it starts and the preferences file.
//!
//! [`Backend`] is what the plugin does to the world, so the surfaces' logic runs in tests with a recording backend. [`Live`] is the
//! backend of a Gnoblin session.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use bingux_shell_host::Say;
use futures_lite::StreamExt;
use gnoblin::process::Stream;
use gnoblin::services::media::{Media, MediaPlayer, PlaybackState};
use gnoblin::services::prelude::ObjectsServicesExt as _;
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{ShowOptions, WindowState, Workspace};
use gnoblin::{Client, Gnoblin, Host, LaunchOptions, LogLevel, Poster, Val};
use zbus::{Connection, MessageStream, Variant, block_on};
use zbus::{MatchRule, message::Type};

use crate::launch::Notice;
use crate::media::{Command, Player};
use crate::state::DockState;
use crate::windows::{Act, Window, WindowId};

/// What the dock does to the world.
pub trait Backend {
    /// Does `act` to a window.
    fn act(&self, act: Act);
    /// Starts the application of `desktop_id` (`launch-application.py`).
    fn launch(&self, group: &str, serial: u64, desktop_id: &str, new_window: bool);
    /// Starts a desktop action of an application.
    fn launch_action(&self, desktop_id: &str, action: &str);
    /// Tells the compositor a launch is on its way; and that it is over.
    fn begin_feedback(&self, group: &str, desktop_id: &str);
    fn end_feedback(&self, group: &str);
    /// Writes what the dock saves: to `bingux.toml`, and to the dock's state file.
    fn save(&self, patch: Option<serde_json::Value>, state: Option<DockState>);
    /// "Could not open <app>".
    fn notify(&self, notice: &Notice);
    /// A tile was used: the search panel closes.
    fn interacted(&self);
    /// Whether a window is maximised, and whether it is fullscreen.
    fn window_flags(&self, id: WindowId) -> (bool, bool);
    /// The workspaces a window can be moved to: where each is in the compositor's list, and its name. Empty when there is one
    /// workspace, or the window's is not known.
    fn move_targets(&self, id: WindowId) -> Vec<(usize, String)>;
    /// The media players of the session, as they read now.
    fn players(&self) -> Vec<Player>;
    /// How far into the track each player that plays is, by bus name: the clock the media service keeps, read now.
    fn positions(&self) -> Vec<(String, f64)>;
    /// Dismisses the notification card `id`, as the card's close button does.
    fn dismiss_notification(&self, id: i64);
    /// Clicks the notification card `id` (`default`) or presses its button `action`.
    fn invoke_notification(&self, id: i64, action: &str);
    /// Does what a card's button asked of the player of bus name `bus`.
    fn media_command(&self, bus: &str, command: Command);
    /// Logs a line.
    fn warn(&self, message: &str);
}

/// The text a launch helper prints before it exits non-zero.
const ERROR_PREFIX: &str = "BINGUX_LAUNCH_ERROR ";

/// What went wrong in a launch, from what the helper printed: its own message, else the end of its diagnostics.
pub fn failure_of(code: Option<i32>, stdout: &str, stderr: &str) -> Option<String> {
    for line in stdout.lines() {
        if let Some(json) = line.strip_prefix(ERROR_PREFIX)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(json)
            && let Some(message) = value.get("message").and_then(serde_json::Value::as_str)
        {
            return Some(message.to_owned());
        }
    }
    if code == Some(0) {
        return None;
    }
    let tail: String = {
        let chars: Vec<char> = stderr.trim().chars().collect();
        chars[chars.len().saturating_sub(2000)..].iter().collect()
    };
    Some(if tail.is_empty() {
        "The application launch service failed.".to_owned()
    } else {
        tail
    })
}

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_OBJECT: &str = "/org/freedesktop/Notifications";
/// How long the failure notice stays open for a press of Retry, in milliseconds: the ten minutes `shell_notify.py` waited
/// (`RETRY_WAIT_SECONDS`) before it closed the notice. The service closes it at that time as `expired`.
const RETRY_WAIT_MS: i32 = 600_000;

/// What the body of a notice needs for the notification server, which reads markup (`html.escape` in `shell_notify.py`).
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Sends "Could not open <name>" with a Retry button and answers the button, as `shell_notify.py` does: a press of Retry starts the
/// app's group again, and the wait ends when the notification closes, whoever closes it (the service closes it when its time is
/// over, so the thread of a notice nobody answers ends with it). Listening starts before the notice is sent, so that the press of
/// a button is never missed. Blocks: it runs on a thread of its own.
fn announce(notice: &Notice, poster: Poster) -> Result<(), String> {
    let connection =
        block_on(Connection::session()).map_err(|error| format!("no session bus: {error}"))?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(NOTIFICATIONS)
        .path(NOTIFICATIONS_OBJECT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut signals = block_on(MessageStream::for_match_rule(rule, &connection, None))
        .map_err(|error| error.to_string())?;
    let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
    hints.insert("category", Variant::from("device.error"));
    let summary = format!("Could not open {}", notice.name);
    let body = escaped(&notice.message);
    let reply = block_on(connection.call_method(
        Some(NOTIFICATIONS),
        NOTIFICATIONS_OBJECT,
        Some(NOTIFICATIONS),
        "Notify",
        &(
            "Bingux",
            0_u32,
            "dialog-error-symbolic",
            summary.as_str(),
            body.as_str(),
            vec!["retry", "Retry"],
            hints,
            RETRY_WAIT_MS,
        ),
    ))
    .map_err(|error| format!("the server rejected the notice: {error}"))?;
    let id = reply
        .body()
        .deserialize::<u32>()
        .map_err(|error| error.to_string())?;
    while let Some(message) = block_on(signals.next()) {
        let Ok(message) = message else {
            break;
        };
        let header = message.header();
        let Some(member) = header.member().map(|member| member.as_str().to_owned()) else {
            continue;
        };
        match member.as_str() {
            "ActionInvoked" => {
                if let Ok((notice_id, action)) = message.body().deserialize::<(u32, String)>()
                    && notice_id == id
                    && action == "retry"
                {
                    let group = notice.group.clone();
                    let _ = poster.post(move |_| crate::plugin::retry_launch(&group));
                    break;
                }
            }
            "NotificationClosed" => {
                if let Ok((closed, _)) = message.body().deserialize::<(u32, u32)>()
                    && closed == id
                {
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The command that starts an application: the helper of `BINGUX_APP_LAUNCHER_HELPER`, else `launch-application.py` from
/// `BINGUX_HELPER_DIR` run with `BINGUX_PYTHON`.
pub fn launch_command(
    env: &dyn Fn(&str) -> Option<String>,
    options: &[&str],
    desktop_id: &str,
) -> Vec<String> {
    let mut command: Vec<String> =
        match env("BINGUX_APP_LAUNCHER_HELPER").filter(|helper| !helper.is_empty()) {
            Some(helper) => vec![helper],
            None => {
                let python = env("BINGUX_PYTHON")
                    .filter(|python| !python.is_empty())
                    .unwrap_or_else(|| "python3".to_owned());
                let directory = env("BINGUX_HELPER_DIR")
                    .filter(|directory| !directory.is_empty())
                    .or_else(bingux_shell_host::install::helper_dir)
                    .unwrap_or_default();
                vec![python, format!("{directory}/launch-application.py")]
            }
        };
    command.extend(options.iter().map(|option| (*option).to_owned()));
    command.push("--".to_owned());
    command.push(desktop_id.to_owned());
    command
}

/// The dock in a Gnoblin session.
pub struct Live {
    g: Gnoblin,
    host: Host,
    poster: Poster,
    /// The launches the compositor is told of, by group.
    feedback: RefCell<HashMap<String, gnoblin::Launch>>,
    sequence: RefCell<u64>,
}

impl Live {
    pub fn new(g: &Gnoblin) -> Self {
        let host = g.host().clone();
        Self {
            g: g.clone(),
            poster: host.poster(),
            host,
            feedback: RefCell::default(),
            sequence: RefCell::new(0),
        }
    }

    fn client(&self, id: WindowId) -> Option<Client> {
        let wanted = id.0.to_string();
        self.g
            .clients()
            .ok()?
            .to_list()
            .ok()?
            .into_iter()
            .find(|client| client.id().is_ok_and(|held| held == wanted))
    }

    /// Reads every window of the compositor's tree.
    pub fn windows(&self) -> Vec<Window> {
        let Ok(windows) = self.host.windows() else {
            return Vec::new();
        };
        windows
            .iter()
            .map(|window| Window {
                id: WindowId(window.id().0),
                toplevel_id: window.get_text("toplevel_id").unwrap_or_default(),
                app_id: window.get_text("app_id").unwrap_or_default(),
                title: window.get_text("title").unwrap_or_default(),
                focused: window.get_bool("focused").unwrap_or(false),
                minimised: window.get_bool("minimised").unwrap_or(false),
                child: window.get_node("parent_window").ok().flatten().is_some(),
            })
            .collect()
    }

    /// The media players, or none when the service is not there.
    fn media_players(&self) -> Vec<MediaPlayer> {
        let Ok(objects) = self.g.objects() else {
            return Vec::new();
        };
        let Ok(services) = objects.services() else {
            return Vec::new();
        };
        let Ok(media) = Media::get(&services) else {
            return Vec::new();
        };
        media.players().unwrap_or_default()
    }

    /// Calls an export of the notifications plugin; what it answers other than `ok` is logged.
    fn notification_call(&self, export: &str, args: &[Val]) {
        match self.host.call_export(export, args) {
            Ok(answer) if answer == "ok" => {}
            Ok(answer) => self.warn(&format!("{export}: {answer}")),
            Err(error) => self.warn(&format!("{export} could not be called: {error}")),
        }
    }

    /// Calls `changed` whenever the media service tells of a change a player card shows: a player comes or goes, its track,
    /// its playback or the clock's position changes, or what it allows does. Nothing is polled: a player that appears later is
    /// watched from the moment it does.
    pub fn watch_media(&self, changed: impl Fn() + Clone + 'static) -> gnoblin::Result<()> {
        let media = Media::get(&self.g.objects()?.services()?)?;
        for player in media.players()? {
            watch_player(&player, &changed)?;
        }
        media
            .on_player_added({
                let changed = changed.clone();
                move |g, player| {
                    if let Err(error) = watch_player(&player, &changed) {
                        g.note(&format!("dock: a media player cannot be watched: {error}"));
                    }
                    changed();
                }
            })?
            .keep();
        media.on_player_removed(move |_, _| changed())?.keep();
        Ok(())
    }

    /// The workspaces of the compositor, in its order.
    fn workspace_list(&self) -> gnoblin::Result<Vec<Workspace>> {
        self.g.workspaces()?.list()
    }

    /// Moves a window to the workspace at `place` in the list.
    fn move_to(&self, client: &Client, place: usize) -> gnoblin::Result<()> {
        let list = self.workspace_list()?;
        match list.get(place) {
            Some(workspace) => client.move_to_workspace(workspace).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Changes a window's minimised, maximised or fullscreen state through the compositor's window state, as a title bar's button and a
    /// key do, not by writing the window's flag: the state's own answer hands the keyboard on when the window that had it is minimised,
    /// keeps the rectangle a maximised window goes back to, and plays the maximise motion. A flag written alone hides the window and
    /// leaves the keyboard with it, so the dock's dot would go on showing it as the window in front.
    fn state(&self, client: &Client, change: Change) -> gnoblin::Result<()> {
        let state = WindowState::get(&self.g.objects()?.std()?)?;
        match change {
            Change::Minimise(true) => state.minimise(client),
            Change::Minimise(false) => state.unminimise(client),
            Change::Maximise(true) => state.maximise(client),
            Change::Maximise(false) => state.unmaximise(client),
            Change::Fullscreen(true) => state.enter_fullscreen(client),
            Change::Fullscreen(false) => state.leave_fullscreen(client),
        }
        .map(|_| ())
    }

    /// Shows the window's workspace, brings the window back, raises it and gives it the keyboard.
    fn activate(client: &Client) -> gnoblin::Result<()> {
        if let Some(workspace) = client.workspace()?
            && !workspace.active()?
        {
            workspace.show_with(&ShowOptions {
                duration: 250.0,
                progress: 0.0,
                output: None,
            })?;
        }
        client.raise()?;
        client.focus()?;
        Ok(())
    }
}

/// A change of a window's state (`Live::state`): the new value of the flag.
#[derive(Clone, Copy)]
enum Change {
    Minimise(bool),
    Maximise(bool),
    Fullscreen(bool),
}

impl Backend for Live {
    fn act(&self, act: Act) {
        let (id, result) = match act {
            Act::Activate(id) => (id, self.client(id).map(|client| Self::activate(&client))),
            Act::Minimise(id, minimised) => (
                id,
                self.client(id)
                    .map(|client| self.state(&client, Change::Minimise(minimised))),
            ),
            Act::Close(id) => (id, self.client(id).map(|client| client.close())),
            Act::Maximise(id, on) => (
                id,
                self.client(id)
                    .map(|client| self.state(&client, Change::Maximise(on))),
            ),
            Act::Fullscreen(id, on) => (
                id,
                self.client(id)
                    .map(|client| self.state(&client, Change::Fullscreen(on))),
            ),
            Act::MoveToWorkspace(id, place) => (
                id,
                self.client(id).map(|client| self.move_to(&client, place)),
            ),
        };
        match result {
            None => self.warn(&format!("window {} is no longer there", id.0)),
            Some(Err(error)) => self.warn(&format!("a window could not be changed: {error}")),
            Some(Ok(())) => {}
        }
    }

    fn launch(&self, group: &str, serial: u64, desktop_id: &str, new_window: bool) {
        let options: &[&str] = if new_window {
            &["--dock-feedback", "--new-window"]
        } else {
            &["--dock-feedback"]
        };
        let env = |name: &str| std::env::var(name).ok();
        let command = launch_command(&env, options, desktop_id);
        let Some((program, arguments)) = command.split_first() else {
            return;
        };
        let poster = self.poster;
        let group = group.to_owned();
        let spawn_failed = group.clone();
        let started = self
            .host
            .command(program.as_str())
            .args(arguments.iter().cloned())
            .stdout(Stream::Capture)
            .stderr(Stream::Capture)
            .on_exit(move |_, exit| {
                if let Some(message) = failure_of(exit.code, &exit.stdout, &exit.stderr) {
                    let group = group.clone();
                    let _ = poster.post(move |_| {
                        crate::plugin::launch_failed(&group, serial, &message);
                    });
                }
            })
            .spawn();
        if let Err(error) = started {
            self.warn(&format!("the launcher could not be started: {error}"));
            let message = format!("The application launcher could not be started: {error}");
            let _ =
                poster.post(move |_| crate::plugin::launch_failed(&spawn_failed, serial, &message));
        }
    }

    fn launch_action(&self, desktop_id: &str, action: &str) {
        let env = |name: &str| std::env::var(name).ok();
        let action_option = format!("--action={action}");
        let command = launch_command(&env, &["--notify-errors", &action_option], desktop_id);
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
            self.warn(&format!("the launcher could not be started: {error}"));
        }
    }

    fn begin_feedback(&self, group: &str, desktop_id: &str) {
        let Ok(launches) = self.g.launches() else {
            return;
        };
        let token = {
            let mut sequence = self.sequence.borrow_mut();
            *sequence += 1;
            format!("dock-{}-{}", std::process::id(), *sequence)
        };
        let options = LaunchOptions {
            timeout_ms: Some(3000),
            listener: None,
        };
        match launches.begin_with(&token, desktop_id, &options) {
            Ok(launch) => {
                self.feedback.borrow_mut().insert(group.to_owned(), launch);
            }
            Err(error) => self.warn(&format!("the compositor was not told of a launch: {error}")),
        }
    }

    fn end_feedback(&self, group: &str) {
        if let Some(launch) = self.feedback.borrow_mut().remove(group) {
            let _ = launch.finish();
        }
    }

    fn save(&self, patch: Option<serde_json::Value>, state: Option<DockState>) {
        let poster = self.poster;
        let spawned = std::thread::Builder::new()
            .name("dock-save".to_owned())
            .spawn(move || {
                if let Some(patch) = patch
                    && let Err(error) = bingux_config::save_tree_patch(&patch)
                {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!("dock: the layout could not be saved: {error}"),
                    );
                }
                if let Some(state) = state
                    && let Err(error) = state.write()
                {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!("dock: the dock's state file could not be written: {error}"),
                    );
                }
            });
        if let Err(error) = spawned {
            self.warn(&format!("the layout could not be saved: {error}"));
        }
    }

    fn notify(&self, notice: &Notice) {
        let poster = self.poster;
        let notice = notice.clone();
        let spawned = std::thread::Builder::new()
            .name("dock-notify".to_owned())
            .spawn(move || {
                if let Err(error) = announce(&notice, poster) {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!("dock: the notification was not delivered: {error}"),
                    );
                }
            });
        if let Err(error) = spawned {
            self.warn(&format!("a notification could not be sent: {error}"));
        }
    }

    fn window_flags(&self, id: WindowId) -> (bool, bool) {
        self.client(id).map_or((false, false), |client| {
            (
                client.maximised().unwrap_or(false),
                client.fullscreen().unwrap_or(false),
            )
        })
    }

    fn move_targets(&self, id: WindowId) -> Vec<(usize, String)> {
        let Some(client) = self.client(id) else {
            return Vec::new();
        };
        let Ok(list) = self.workspace_list() else {
            return Vec::new();
        };
        if list.len() < 2 {
            return Vec::new();
        }
        let current = client
            .workspace()
            .ok()
            .flatten()
            .and_then(|workspace| workspace.id().ok());
        list.iter()
            .enumerate()
            .filter(|(_, workspace)| workspace.id().ok() != current)
            .map(|(place, workspace)| {
                let name = workspace.name().unwrap_or_default();
                let name = if name.is_empty() {
                    format!("Workspace {}", place + 1)
                } else {
                    name
                };
                (place, name)
            })
            .collect()
    }

    fn players(&self) -> Vec<Player> {
        self.media_players()
            .iter()
            .filter_map(|player| {
                Some(Player {
                    id: player.bus_name().ok()?,
                    identity: player.identity().unwrap_or_default(),
                    desktop_entry: player.desktop_entry().unwrap_or_default(),
                    title: player.title().unwrap_or_default(),
                    artist: player.artist().unwrap_or_default().join(", "),
                    art_url: player.art_url().unwrap_or_default(),
                    playing: player.playback().ok() == Some(PlaybackState::Playing),
                    position: player.position().unwrap_or(0.0),
                    length: player.length().ok().flatten().unwrap_or(0.0),
                    can_play: player.can_play().unwrap_or(false),
                    can_pause: player.can_pause().unwrap_or(false),
                    can_seek: player.can_seek().unwrap_or(false),
                    can_next: player.can_go_next().unwrap_or(false),
                    can_previous: player.can_go_previous().unwrap_or(false),
                })
            })
            .collect()
    }

    fn dismiss_notification(&self, id: i64) {
        self.notification_call(
            bingux_shell_host::notifications::DISMISS_EXPORT,
            &[Val::Int(id)],
        );
    }

    fn invoke_notification(&self, id: i64, action: &str) {
        self.notification_call(
            bingux_shell_host::notifications::INVOKE_EXPORT,
            &[Val::Int(id), Val::Text(action.to_owned())],
        );
    }

    fn positions(&self) -> Vec<(String, f64)> {
        self.media_players()
            .iter()
            .filter(|player| player.playback().ok() == Some(PlaybackState::Playing))
            .filter_map(|player| Some((player.bus_name().ok()?, player.position().ok()?)))
            .collect()
    }

    fn media_command(&self, bus: &str, command: Command) {
        let Some(player) = self
            .media_players()
            .into_iter()
            .find(|player| player.bus_name().is_ok_and(|name| name == bus))
        else {
            self.warn(&format!("the player {bus} is no longer there"));
            return;
        };
        let operation = match command {
            Command::Previous => player.previous(),
            Command::Next => player.next(),
            Command::Play => player.play(),
            Command::Pause => player.pause(),
            Command::SeekBy(seconds) => player.seek(seconds),
            Command::SeekTo(seconds) => player.set_position(seconds),
        };
        let name = bus.to_owned();
        let settled = operation.and_then(|operation| {
            operation.catch(move |g, error, code| {
                g.note(&format!("dock: the player {name} refused: {code}: {error}"));
                Ok(())
            })
        });
        if let Err(error) = settled {
            self.warn(&format!("a player could not be asked: {error}"));
        }
    }

    fn interacted(&self) {
        let _ = self.host.emit_event("bingux.dock.interacted", &[]);
    }

    fn warn(&self, message: &str) {
        self.host.say(LogLevel::Warn, &format!("dock: {message}"));
    }
}

/// Subscribes `changed` to everything of `player` that a card shows: the track, playback, clock, and what it allows.
fn watch_player(
    player: &MediaPlayer,
    changed: &(impl Fn() + Clone + 'static),
) -> gnoblin::Result<()> {
    player
        .on_track_changed({
            let changed = changed.clone();
            move |_| changed()
        })?
        .keep();
    player
        .on_playback_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_position_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_can_play_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_can_pause_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_can_seek_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_can_go_next_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_can_go_previous_changed({
            let changed = changed.clone();
            move |_, _| changed()
        })?
        .keep();
    player
        .on_removed({
            let changed = changed.clone();
            move |_| changed()
        })?
        .keep();
    Ok(())
}

/// Where the preferences are, for the worker that watches them.
pub fn preferences_file() -> PathBuf {
    bingux_config::config_path()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_names_its_own_error_and_a_silent_failure_gets_the_end_of_its_diagnostics() {
        let json =
            r#"BINGUX_LAUNCH_ERROR {"name":"X","message":"Application launch was rejected"}"#;
        assert_eq!(
            failure_of(Some(1), json, "noise").as_deref(),
            Some("Application launch was rejected")
        );
        assert_eq!(
            failure_of(Some(1), "", "  broke  ").as_deref(),
            Some("broke")
        );
        assert_eq!(
            failure_of(Some(1), "", "").as_deref(),
            Some("The application launch service failed.")
        );
        assert_eq!(failure_of(Some(0), "fine", ""), None);
    }

    #[test]
    fn the_command_is_the_helper_or_python_with_the_script() {
        let none = |_: &str| None;
        assert_eq!(
            launch_command(&none, &["--dock-feedback"], "a.desktop"),
            [
                "python3",
                "/launch-application.py",
                "--dock-feedback",
                "--",
                "a.desktop"
            ]
        );
        let env = |name: &str| match name {
            "BINGUX_APP_LAUNCHER_HELPER" => Some("/bin/launch".to_owned()),
            _ => None,
        };
        assert_eq!(
            launch_command(&env, &["--new-window"], "b.desktop"),
            ["/bin/launch", "--new-window", "--", "b.desktop"]
        );
    }
}
