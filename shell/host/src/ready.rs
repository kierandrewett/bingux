//! Telling the session manager what the shell has put on screen.
//!
//! When bsm hosts the session (`BSM_SESSION_ID` is set), its bridge holds the reveal of the desktop until the shell says
//! that every surface it owes is showing its first frame. The shell says so as JSON lines on `$XDG_RUNTIME_DIR/bsm/ready.sock`
//! (`docs/bsm/shell-integration.md`, "Readiness"). A plugin reports with [`Ready`]:
//!
//! 1. [`Ready::launched`] once, when the plugin has made every surface it owes, naming the roles;
//! 2. [`Ready::surface`] per output and role, `mapped: false` as soon as the surface exists on the output (so the bridge learns
//!    the output early) and `mapped: true` once its content is final, which for a picture is when it is shown;
//! 3. [`Ready::withdraw`] when an output goes.
//!
//! The `ready` line is not asked for: it is derived, as the QML probe did, from the surfaces. A component is ready when it
//! has launched and every surface it declared is mapped.
//!
//! The connection is the plugin's own and runs on a thread of its own, so a missing or slow bridge never delays a frame.
//! Each connection starts from nothing and is sent the whole current state, so a restarted bridge or plugin reports everything
//! again; within a connection a line is sent only when it changes. A refused socket is retried after 0.5 s, doubling to 15 s.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use gnoblin::{Host, LogLevel};

use crate::log::Say;

/// Where the bridge listens, relative to `$XDG_RUNTIME_DIR`.
const SOCKET: &str = "bsm/ready.sock";
/// The first wait before another attempt to connect, and the longest.
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_secs(15);
/// How often an idle connection is checked for a bridge that went away.
const WATCH: Duration = Duration::from_millis(250);
/// A write to a bridge that does not read gives up after this.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// What a plugin has said, as the lines it comes to. No I/O: the tests run it directly.
#[derive(Debug, Default)]
struct State {
    required: Option<Vec<String>>,
    /// (output, role) to mapped.
    surfaces: BTreeMap<(String, String), bool>,
}

impl State {
    /// The lines that describe the state, keyed by what they say, in the order they are sent: launched, surfaces, ready.
    /// Nothing is described before `launched`.
    fn lines(&self, generation: &str, component: &str) -> Vec<(String, String)> {
        let Some(required) = &self.required else {
            return Vec::new();
        };
        let line = |event: &str, fields: &str| {
            format!(
                r#"{{"generation":{},"component":{},"event":"{event}"{fields}}}"#,
                json(generation),
                json(component)
            )
        };
        let roles = required.iter().map(|role| json(role)).collect::<Vec<_>>();
        let mut lines = vec![(
            "launched".to_owned(),
            line("launched", &format!(r#","required":[{}]"#, roles.join(","))),
        )];
        for ((output, role), mapped) in &self.surfaces {
            lines.push((
                format!("surface:{output}:{role}"),
                line(
                    "surface",
                    &format!(
                        r#","output":{},"role":{},"mapped":{mapped}"#,
                        json(output),
                        json(role)
                    ),
                ),
            ));
        }
        if !self.surfaces.is_empty() && self.surfaces.values().all(|mapped| *mapped) {
            lines.push(("ready".to_owned(), line("ready", "")));
        }
        lines
    }
}

/// What to write now. `sent` is what this connection was last told, by key; it becomes what it now has been told. A surface
/// that was mapped and is no longer described is withdrawn with `mapped: false`, which also takes back an earlier `ready`.
fn diff(
    state: &State,
    generation: &str,
    component: &str,
    sent: &mut BTreeMap<String, String>,
) -> Vec<String> {
    let desired = state.lines(generation, component);
    let wanted: BTreeSet<&str> = desired.iter().map(|(key, _)| key.as_str()).collect();
    let mut out = Vec::new();
    for ((output, role), line) in sent
        .iter()
        .filter_map(|(key, line)| {
            let rest = key.strip_prefix("surface:")?;
            let (output, role) = rest.rsplit_once(':')?;
            Some(((output.to_owned(), role.to_owned()), line.clone()))
        })
        .collect::<Vec<_>>()
    {
        let key = format!("surface:{output}:{role}");
        if !wanted.contains(key.as_str()) && line.ends_with(r#""mapped":true}"#) {
            out.push(line.replace(r#""mapped":true}"#, r#""mapped":false}"#));
        }
    }
    sent.retain(|key, _| wanted.contains(key.as_str()));
    for (key, line) in desired {
        if sent.get(&key) != Some(&line) {
            out.push(line.clone());
            sent.insert(key, line);
        }
    }
    out
}

/// A string as a JSON string.
fn json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `text` is a generation the bridge accepts: a decimal number of 1 to 20 digits.
fn is_generation(text: &str) -> bool {
    !text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())
}

enum Command {
    Launched(Vec<String>),
    Surface(String, String, bool),
    Withdraw(String, String),
}

/// The plugin's report to the bridge. Cheap to clone; every clone speaks on the one connection. The connection ends when the
/// last clone is dropped.
#[derive(Clone)]
pub struct Ready {
    commands: Sender<Command>,
}

impl Ready {
    /// The report of `component` (`wallpaper` or `desktop`) as the process's environment says: see [`Ready::hosted`]. A session
    /// that bsm hosts with a malformed generation is said once in the log, because the bridge would ignore every line.
    pub fn from_env(host: &Host, component: &str) -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok();
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let session = var("BSM_SESSION_ID");
        let generation = var("BSM_GENERATION");
        if session
            .as_deref()
            .is_some_and(|session| !session.is_empty())
            && !is_generation(generation.as_deref().unwrap_or_default())
        {
            host.say(
                LogLevel::Warn,
                "[bsm] BSM_GENERATION is missing or not a decimal number; readiness is not reported",
            );
        }
        Self::hosted(
            session.as_deref(),
            generation.as_deref(),
            runtime.as_deref(),
            component,
        )
    }

    /// The report of `component` when bsm hosts the session: `session` (`BSM_SESSION_ID`) is set and not empty, and
    /// `generation` (`BSM_GENERATION`) is a decimal number of 1 to 20 digits. Otherwise `None` and nothing is reported.
    pub fn hosted(
        session: Option<&str>,
        generation: Option<&str>,
        runtime: Option<&Path>,
        component: &str,
    ) -> Option<Self> {
        if session.is_none_or(str::is_empty) {
            return None;
        }
        let generation = generation.unwrap_or_default();
        if !is_generation(generation) {
            return None;
        }
        Self::connect(&runtime?.join(SOCKET), generation, component).ok()
    }

    /// A report to the bridge listening on `socket`. The connection is made on its thread, and made again whenever it is lost.
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn connect(socket: &Path, generation: &str, component: &str) -> std::io::Result<Self> {
        let (commands, receive) = mpsc::channel();
        let link = Link {
            socket: socket.to_path_buf(),
            generation: generation.to_owned(),
            component: component.to_owned(),
        };
        thread::Builder::new()
            .name("bingux-ready".into())
            .spawn(move || link.run(&receive))?;
        Ok(Self { commands })
    }

    /// The plugin has made every surface it owes, of `roles`. Say it once the surfaces exist, before they have content.
    pub fn launched(&self, roles: &[&str]) {
        let roles = roles.iter().map(|role| (*role).to_owned()).collect();
        let _ = self.commands.send(Command::Launched(roles));
    }

    /// The surface of `role` on `output` (the connector's name) exists, and its content is final when `mapped`.
    pub fn surface(&self, output: &str, role: &str, mapped: bool) {
        let _ = self
            .commands
            .send(Command::Surface(output.to_owned(), role.to_owned(), mapped));
    }

    /// The surface of `role` on `output` is gone.
    pub fn withdraw(&self, output: &str, role: &str) {
        let _ = self
            .commands
            .send(Command::Withdraw(output.to_owned(), role.to_owned()));
    }
}

struct Link {
    socket: PathBuf,
    generation: String,
    component: String,
}

/// Where the connection to the bridge is.
enum Connection {
    /// Not connected: try again at `retry_at`, and after that wait `delay` more, up to the longest. `warned` is whether the
    /// failure has been said since the last connection.
    Down {
        retry_at: Instant,
        delay: Duration,
        warned: bool,
    },
    /// Connected: every line of the state has been told to it or is about to be.
    Up(UnixStream),
}

impl Connection {
    fn down_now() -> Self {
        Self::Down {
            retry_at: Instant::now(),
            delay: FIRST_RETRY,
            warned: false,
        }
    }
}

impl Link {
    fn run(&self, commands: &mpsc::Receiver<Command>) {
        let mut state = State::default();
        let mut sent = BTreeMap::new();
        let mut connection = Connection::down_now();
        loop {
            let wait = match &connection {
                Connection::Up(_) => WATCH,
                Connection::Down { retry_at, .. } => {
                    retry_at.saturating_duration_since(Instant::now())
                }
            };
            match commands.recv_timeout(wait) {
                Ok(command) => {
                    apply(&mut state, command);
                    while let Ok(command) = commands.try_recv() {
                        apply(&mut state, command);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            connection = match connection {
                Connection::Up(mut stream) => {
                    if gone(&mut stream) {
                        Connection::down_now()
                    } else {
                        Connection::Up(stream)
                    }
                }
                Connection::Down {
                    retry_at,
                    delay,
                    warned,
                } if Instant::now() >= retry_at => self.attempt(delay, warned, &mut sent),
                other => other,
            };
            if let Connection::Up(stream) = &mut connection {
                let lines = diff(&state, &self.generation, &self.component, &mut sent);
                if !lines.is_empty() {
                    let mut text = lines.join("\n");
                    text.push('\n');
                    if stream.write_all(text.as_bytes()).is_err() {
                        connection = Connection::Down {
                            retry_at: Instant::now() + FIRST_RETRY,
                            delay: FIRST_RETRY,
                            warned: false,
                        };
                    }
                }
            }
        }
    }

    /// One try at the bridge. A new connection has been told nothing.
    ///
    /// This runs on the report's own thread, which writes to standard error: a pipe that is full holds the report, not the plugin thread.
    #[allow(clippy::disallowed_macros)]
    fn attempt(
        &self,
        delay: Duration,
        warned: bool,
        sent: &mut BTreeMap<String, String>,
    ) -> Connection {
        match UnixStream::connect(&self.socket) {
            Ok(stream) => {
                let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
                sent.clear();
                Connection::Up(stream)
            }
            Err(error) => {
                if !warned {
                    eprintln!(
                        "[bsm] cannot reach {} ({error}); retrying quietly",
                        self.socket.display()
                    );
                }
                Connection::Down {
                    retry_at: Instant::now() + delay,
                    delay: (delay * 2).min(LONGEST_RETRY),
                    warned: true,
                }
            }
        }
    }
}

fn apply(state: &mut State, command: Command) {
    match command {
        Command::Launched(roles) => state.required = Some(roles),
        Command::Surface(output, role, mapped) => {
            state.surfaces.insert((output, role), mapped);
        }
        Command::Withdraw(output, role) => {
            state.surfaces.remove(&(output, role));
        }
    }
}

/// Did the bridge close the connection? It never sends anything, so a read that returns is the end of it.
fn gone(stream: &mut UnixStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0u8; 64];
    let ended = match stream.read(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
    };
    ended || stream.set_nonblocking(false).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn described(state: &State) -> Vec<String> {
        state
            .lines("7", "wallpaper")
            .into_iter()
            .map(|(_, line)| line)
            .collect()
    }

    fn state(surfaces: &[(&str, bool)]) -> State {
        State {
            required: Some(vec!["wallpaper".into()]),
            surfaces: surfaces
                .iter()
                .map(|(output, mapped)| (((*output).to_owned(), "wallpaper".to_owned()), *mapped))
                .collect(),
        }
    }

    #[test]
    fn nothing_is_described_before_launched() {
        assert!(State::default().lines("7", "wallpaper").is_empty());
    }

    #[test]
    fn launched_then_surfaces_then_ready_only_when_every_surface_is_mapped() {
        let waiting = described(&state(&[("Meta-0", false)]));
        assert_eq!(
            waiting,
            [
                r#"{"generation":"7","component":"wallpaper","event":"launched","required":["wallpaper"]}"#,
                r#"{"generation":"7","component":"wallpaper","event":"surface","output":"Meta-0","role":"wallpaper","mapped":false}"#,
            ]
        );
        let half = described(&state(&[("Meta-0", true), ("Meta-1", false)]));
        assert!(
            half.iter().all(|line| !line.contains(r#""event":"ready""#)),
            "{half:?}"
        );
        let done = described(&state(&[("Meta-0", true), ("Meta-1", true)]));
        assert_eq!(
            done.last().map(String::as_str),
            Some(r#"{"generation":"7","component":"wallpaper","event":"ready"}"#)
        );
        assert_eq!(done.len(), 4);
    }

    #[test]
    fn launched_with_no_surface_is_not_ready() {
        let lines = described(&state(&[]));
        assert_eq!(lines.len(), 1, "launched alone: {lines:?}");
    }

    #[test]
    fn a_connection_is_told_only_what_changed_and_a_vanished_surface_is_withdrawn() {
        let mut sent = BTreeMap::new();
        let first = diff(&state(&[("Meta-0", false)]), "7", "wallpaper", &mut sent);
        assert_eq!(first.len(), 2);
        assert!(
            diff(&state(&[("Meta-0", false)]), "7", "wallpaper", &mut sent).is_empty(),
            "nothing changed"
        );
        let mapped = diff(&state(&[("Meta-0", true)]), "7", "wallpaper", &mut sent);
        assert_eq!(mapped.len(), 2, "the surface, then ready: {mapped:?}");
        assert!(mapped[1].contains(r#""event":"ready""#));
        // The output goes: the mapped surface is withdrawn, and ready is not said again.
        let gone = diff(&state(&[]), "7", "wallpaper", &mut sent);
        assert_eq!(gone.len(), 1, "{gone:?}");
        assert!(
            gone[0].contains(r#""output":"Meta-0""#) && gone[0].ends_with(r#""mapped":false}"#)
        );
        // A surface that was only declared is dropped without a word.
        let mut sent = BTreeMap::new();
        diff(&state(&[("Meta-1", false)]), "7", "wallpaper", &mut sent);
        assert!(diff(&state(&[]), "7", "wallpaper", &mut sent).is_empty());
    }

    #[test]
    fn a_surface_unmapped_again_takes_ready_back() {
        let mut sent = BTreeMap::new();
        diff(&state(&[("Meta-0", true)]), "7", "wallpaper", &mut sent);
        let lines = diff(&state(&[("Meta-0", false)]), "7", "wallpaper", &mut sent);
        assert_eq!(lines.len(), 1);
        assert!(
            !sent.contains_key("ready"),
            "ready is forgotten so that it is sent again"
        );
        let again = diff(&state(&[("Meta-0", true)]), "7", "wallpaper", &mut sent);
        assert!(again.iter().any(|line| line.contains(r#""event":"ready""#)));
    }

    #[test]
    fn names_are_escaped() {
        assert_eq!(json("a\"b\\c\n"), r#""a\"b\\c\u000a""#);
    }
}
