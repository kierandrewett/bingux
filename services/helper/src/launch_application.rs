//! `bingux-helper launch-application`: launch a desktop entry or one of its actions through GIO.
//!
//! The dock starts it for a tile (`--dock-feedback`, `--new-window`, `--action=ID`) and the search service starts it with
//! the desktop ID alone. It prints `BINGUX_LAUNCH_ERROR {"name":..,"message":..}` on standard output when a launch failed
//! and exits 1; `--notify-errors` also posts a "Could not open <app>" notification.
//!
//! ```text
//! bingux-helper launch-application [--dock-feedback] [--notify-errors] [--report-timeout]
//!                                  [--new-window | --action ID] [--] DESKTOP_ID
//! ```
//!
//! `--dock-feedback` and `--notify-errors` start the launch again in the user manager (`systemd-run --user`, with
//! `--host-launch`), so an application does not inherit this process's namespace or its pipes. `--dock-feedback` then waits
//! for the result that launch writes to a private file (`--feedback-file`).
//!
//! A desktop entry is found by its ID (`org.example.App` or `org.example.App.desktop`); `steam_app_<number>` is a Steam game,
//! started through the `steam:` URI handler. An entry that is `DBusActivatable` is started through the session bus, and the
//! helper returns once the application owns its name there: GIO queues the call to `Activate` and does not wait, so a
//! launcher that exits at once takes the call with it. Any other entry is started from its `Exec` line, and the helper
//! watches the process for four seconds: an exit with a non-zero code or a signal is a failed launch.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use gio::glib;
use gio::prelude::*;
use serde_json::{Value, json};

mod context;

use crate::process::{Ran, run_with_timeout};
use context::LaunchContext;

/// How long a synchronous launch has to be accepted before it counts as blocked.
const LAUNCH_ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a D-Bus activatable application has to take its bus name once the session bus is asked to start it.
const BUS_ACTIVATION_TIMEOUT: Duration = Duration::from_secs(15);
const HOST_MANAGER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the host launch has to write its result.
const FEEDBACK_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a started process is watched for an early failure.
const WATCH_TIMEOUT: Duration = Duration::from_secs(4);
const GRAPHICAL_ENVIRONMENT: [&str; 3] = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"];
const NO_WINDOW: &str = "No application window appeared before the launch timeout. The application may still be starting or running in the background.";
const USAGE: &str = "usage: bingux-helper launch-application [-h] [--dock-feedback] [--report-timeout] [--notify-errors]\n                                        [--new-window | --action ACTION] desktop_id";

static FEEDBACK_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
static LAST_ERROR: Mutex<Option<(String, String)>> = Mutex::new(None);

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    feedback_file: Option<PathBuf>,
    dock_feedback: bool,
    host_launch: bool,
    activation_token: Option<String>,
    report_timeout: bool,
    notify_errors: bool,
    new_window: bool,
    action: Option<String>,
    desktop_id: String,
}

/// What `argparse` printed for a bad command line: the message after `error: `.
#[derive(Debug, PartialEq, Eq)]
struct Usage(String);

fn parse(arguments: &[String]) -> Result<Option<Args>, Usage> {
    let mut args = Args::default();
    let mut positional: Vec<&str> = Vec::new();
    let mut iterator = arguments.iter().map(String::as_str);
    let mut only_positional = false;
    while let Some(argument) = iterator.next() {
        if only_positional || !argument.starts_with('-') || argument == "-" {
            positional.push(argument);
            continue;
        }
        if argument == "--" {
            only_positional = true;
            continue;
        }
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (argument, None),
        };
        let mut value = |what: &str| -> Result<String, Usage> {
            inline
                .map(str::to_owned)
                .or_else(|| iterator.next().map(str::to_owned))
                .ok_or_else(|| Usage(format!("argument {what}: expected one argument")))
        };
        match name {
            "-h" | "--help" => return Ok(None),
            "--feedback-file" => {
                args.feedback_file = Some(PathBuf::from(value("--feedback-file")?))
            }
            "--activation-token" => args.activation_token = Some(value("--activation-token")?),
            "--action" => args.action = Some(value("--action")?),
            "--dock-feedback" => args.dock_feedback = true,
            "--host-launch" => args.host_launch = true,
            "--report-timeout" => args.report_timeout = true,
            "--notify-errors" => args.notify_errors = true,
            "--new-window" => args.new_window = true,
            _ => return Err(Usage(format!("unrecognized arguments: {argument}"))),
        }
    }
    if args.new_window && args.action.is_some() {
        return Err(Usage(
            "argument --action: not allowed with argument --new-window".to_owned(),
        ));
    }
    let mut positional = positional.into_iter();
    let Some(id) = positional.next() else {
        return Err(Usage(
            "the following arguments are required: desktop_id".to_owned(),
        ));
    };
    let extra: Vec<&str> = positional.collect();
    if !extra.is_empty() {
        return Err(Usage(format!(
            "unrecognized arguments: {}",
            extra.join(" ")
        )));
    }
    args.desktop_id = id.to_owned();
    Ok(Some(args))
}

/// Runs the launcher with the arguments after `launch-application`. The exit status is 0 for a launch, 1 for a failed one and
/// 2 for a bad command line.
pub fn run(arguments: Vec<String>) -> ExitCode {
    let args = match parse(&arguments) {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => return usage_error(&error),
    };
    // SAFETY: nothing else has started a thread yet, so no other thread reads the environment.
    unsafe {
        std::env::remove_var("XDG_ACTIVATION_TOKEN");
        std::env::remove_var("DESKTOP_STARTUP_ID");
    }
    let _ = FEEDBACK_PATH.set(args.feedback_file.clone());
    match start(&args, &arguments) {
        Ok(code) => finish(code),
        Err(error) => usage_error(&error),
    }
}

fn usage_error(error: &Usage) -> ExitCode {
    eprintln!(
        "{USAGE}\nbingux-helper launch-application: error: {}",
        error.0
    );
    ExitCode::from(2)
}

/// Writes the result for `--feedback-file` and ends the process.
fn finish(code: i32) -> ! {
    if let Some(Some(path)) = FEEDBACK_PATH.get() {
        let error = LAST_ERROR
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(name, message)| json!({"name": name, "message": message}));
        let temporary = path.with_extension("tmp");
        let written = std::fs::write(
            &temporary,
            json!({"code": code, "error": error}).to_string(),
        )
        .and_then(|()| std::fs::rename(&temporary, path));
        if let Err(error) = written {
            eprintln!("Could not return launch result: {error}");
        }
    }
    std::process::exit(code)
}

/// What the command line asks for: the launch in the host's user manager, or the launch here.
fn start(args: &Args, arguments: &[String]) -> Result<i32, Usage> {
    // A development runtime may use a private user namespace. Flatpak must start from the host user manager, not inherit that
    // nested namespace.
    if args.host_launch || !(args.notify_errors || args.dock_feedback) {
        return launch_local(args);
    }
    let mut command: Vec<String> = [
        "systemd-run",
        "--user",
        "--collect",
        "--quiet",
        "--property=ExitType=cgroup",
        "--property=SyslogIdentifier=bingux-app-launch",
        "--",
    ]
    .map(str::to_owned)
    .to_vec();
    let program = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_or_else(
            |_| "bingux-helper".to_owned(),
            |path| path.to_string_lossy().into_owned(),
        );
    command.extend([
        program,
        "launch-application".to_owned(),
        "--host-launch".to_owned(),
    ]);
    if !args.dock_feedback {
        command.extend(arguments.iter().cloned());
        return match run_with_timeout(&command, HOST_MANAGER_TIMEOUT) {
            Ok(Ran::TimedOut) => Ok(report_failure(
                &args.desktop_id,
                "The host application launcher did not respond. It may be blocked by a full filesystem.",
                args.notify_errors,
            )),
            Ok(Ran::Finished { success: true, .. }) => Ok(0),
            _ => launch_local(args),
        };
    }
    // A private result file survives the host namespace boundary without tying application stdout or lifetime to the shell's
    // process pipes.
    let directory = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime) => tempfile::Builder::new()
            .prefix("bingux-launch-")
            .tempdir_in(runtime),
        None => tempfile::Builder::new().prefix("bingux-launch-").tempdir(),
    };
    let directory = match directory {
        Ok(directory) => directory,
        Err(_) => return launch_local(args),
    };
    let feedback = directory.path().join("result.json");
    command.extend([
        "--feedback-file".to_owned(),
        feedback.to_string_lossy().into_owned(),
    ]);
    command.extend(arguments.iter().cloned());
    match run_with_timeout(&command, HOST_MANAGER_TIMEOUT) {
        Ok(Ran::TimedOut) => {
            return Ok(report_failure(
                &args.desktop_id,
                "The host application launcher did not respond. It may be blocked by a full filesystem.",
                false,
            ));
        }
        // If the user manager is still refusing transient units after space was reclaimed, launch in the current session. This
        // keeps ordinary native apps usable without requiring logout.
        Ok(Ran::Finished { success: true, .. }) => {}
        _ => return launch_local(args),
    }
    let deadline = Instant::now() + FEEDBACK_TIMEOUT;
    while Instant::now() < deadline {
        if let Some(outcome) = read_feedback(&feedback) {
            if let Some(error) = outcome.get("error").filter(|error| !error.is_null()) {
                print_line(&format!("BINGUX_LAUNCH_ERROR {error}"));
            }
            return Ok(outcome
                .get("code")
                .and_then(Value::as_i64)
                .map_or(1, |code| i32::try_from(code).unwrap_or(1)));
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(report_failure(
        &args.desktop_id,
        "The application launcher did not respond. The app may still be starting.",
        false,
    ))
}

fn read_feedback(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn print_line(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Uses the current session display even when the caller started before it.
fn refresh_graphical_environment() {
    let Ok(Ran::Finished {
        success: true,
        stdout,
    }) = run_with_timeout(
        &["systemctl", "--user", "show-environment"],
        Duration::from_secs(2),
    )
    else {
        return;
    };
    for (name, value) in graphical_environment(&String::from_utf8_lossy(&stdout)) {
        // SAFETY: this runs before the launch starts a thread (the timeout watchdog and GIO's workers come later).
        unsafe { std::env::set_var(name, value) };
    }
}

/// The display variables a `systemctl --user show-environment` listing holds.
fn graphical_environment(listing: &str) -> Vec<(&str, &str)> {
    listing
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, value)| {
            GRAPHICAL_ENVIRONMENT.contains(name) && !value.is_empty() && !value.contains('\0')
        })
        .collect()
}

/// Records a failure, tells the caller on standard output and in the journal, and posts a notification when asked to.
fn report_failure(name: &str, message: &str, notify: bool) -> i32 {
    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((name.to_owned(), message.to_owned()));
    print_line(&format!(
        "BINGUX_LAUNCH_ERROR {}",
        json!({"name": name, "message": message})
    ));
    eprintln!("Could not launch {name}: {message}");
    if notify && let Err(error) = post_notice(name, message) {
        eprintln!("Launch error notification failed: {}", error.message());
    }
    1
}

fn post_notice(name: &str, message: &str) -> Result<(), glib::Error> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let body: String = message.chars().take(1000).collect();
    let parameters = (
        "Bingux",
        0u32,
        "dialog-error",
        format!("Could not open {name}"),
        body,
        Vec::<String>::new(),
        HashMap::<String, glib::Variant>::new(),
        -1i32,
    )
        .to_variant();
    bus.call_sync(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&parameters),
        None,
        gio::DBusCallFlags::NONE,
        3000,
        gio::Cancellable::NONE,
    )
    .map(|_| ())
}

/// The text of a `glib::Error` as the launcher has always printed it: `domain: message (code)`.
fn glib_text(error: &glib::Error) -> String {
    format!(
        "{}: {} ({})",
        error.domain().as_str(),
        error.message(),
        error.code()
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Pending,
    Done,
    Fired,
}

/// Bounds a synchronous desktop launch so one broken app cannot wedge launchers: a call that has not returned after five
/// seconds is reported as a failed launch of `name` and ends the process.
fn call_with_timeout<T>(name: &str, notify: bool, call: impl FnOnce() -> T) -> T {
    let state = Arc::new((Mutex::new(Phase::Pending), Condvar::new()));
    let watched = Arc::clone(&state);
    let name = name.to_owned();
    thread::spawn(move || {
        let (lock, wake) = &*watched;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut phase, _) = wake
            .wait_timeout_while(guard, LAUNCH_ACCEPT_TIMEOUT, |phase| {
                *phase == Phase::Pending
            })
            .unwrap_or_else(|e| e.into_inner());
        if *phase != Phase::Pending {
            return;
        }
        *phase = Phase::Fired;
        drop(phase);
        finish(report_failure(
            &name,
            "The desktop entry did not respond while starting. It may be blocked by a full filesystem.",
            notify,
        ));
    });
    let value = call();
    let (lock, wake) = &*state;
    let mut phase = lock.lock().unwrap_or_else(|e| e.into_inner());
    if *phase == Phase::Fired {
        drop(phase);
        // The watchdog is writing the failure and ends the process.
        loop {
            thread::park();
        }
    }
    *phase = Phase::Done;
    wake.notify_all();
    value
}

/// The session bus name GIO activates `entry` on, or `None` when GIO starts it from its `Exec` line.
///
/// GIO's own rule (`app_id` in gdesktopappinfo.c): the entry says `DBusActivatable=true` and its file name, without
/// `.desktop`, is a bus name.
fn bus_application(entry: &gio::DesktopAppInfo) -> Option<String> {
    let filename = entry.filename()?;
    let file = filename.file_name()?.to_str()?;
    let name = file.strip_suffix(".desktop")?;
    (entry.boolean("DBusActivatable") && gio::dbus_is_name(name) && !name.starts_with(':'))
        .then(|| name.to_owned())
}

/// The bus's own text for an error, without the `GDBus.Error:org.freedesktop.DBus.Error.X: ` prefix GIO puts on a remote error.
fn without_remote_prefix(message: &str) -> &str {
    let Some(rest) = message.strip_prefix("GDBus.Error:") else {
        return message;
    };
    let name = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(rest.len());
    rest[name..].strip_prefix(": ").unwrap_or(message)
}

/// Returns once `name` has an owner on the session bus, starting the application through its service file if need be.
///
/// GIO activates an application with `org.freedesktop.Application.Activate` (or `ActivateAction`) and does not wait for the
/// reply: it queues the call, returns, and the launcher exits. A call to a name that nobody owns yet waits in the bus for the
/// service to start, and the bus drops it when its sender has gone by then, so the application starts, is told nothing and
/// quits again when it is idle. The reply to `StartServiceByName` comes when the name has an owner; a call GIO sends after
/// that goes straight to the application, whether or not the launcher is still there.
fn start_bus_application(name: &str) -> Result<(), String> {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        // GIO finds no bus either and starts the application from its Exec line: there is nothing to wait for.
        return Ok(());
    };
    let timeout = i32::try_from(BUS_ACTIVATION_TIMEOUT.as_millis()).unwrap_or(i32::MAX);
    let ask = |method: &str, parameters: glib::Variant, reply: Option<&glib::VariantTy>| {
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            method,
            Some(&parameters),
            reply,
            gio::DBusCallFlags::NONE,
            timeout,
            gio::Cancellable::NONE,
        )
    };
    let started = (|| {
        // An application that is running owns its name whether or not a service file names it.
        let owned = ask(
            "NameHasOwner",
            (name,).to_variant(),
            glib::VariantTy::new("(b)").ok(),
        )?;
        if owned.get::<(bool,)>().is_some_and(|(owned,)| owned) {
            return Ok(());
        }
        ask("StartServiceByName", (name, 0u32).to_variant(), None).map(|_| ())
    })();
    started.map_err(|error: glib::Error| {
        if error.matches(gio::IOErrorEnum::TimedOut) {
            format!(
                "The application did not take its name on the session bus within {} seconds.",
                BUS_ACTIVATION_TIMEOUT.as_secs()
            )
        } else {
            without_remote_prefix(error.message()).to_owned()
        }
    })
}

/// Returns once the calls GIO queued on the session bus are written to it: GIO's own flush is not waited for.
fn flush_session_bus() -> Result<(), String> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .and_then(|bus| bus.flush_sync(gio::Cancellable::NONE))
        .map_err(|error| {
            format!(
                "The application could not be told to open: {}",
                error.message()
            )
        })
}

fn launch_and_watch(
    entry: &gio::DesktopAppInfo,
    context: &LaunchContext,
    name: &str,
    notify: bool,
) -> Result<(), String> {
    let mut children: Vec<i32> = Vec::new();
    let mut on_pid = |_: &gio::DesktopAppInfo, pid: glib::Pid| children.push(pid.0);
    call_with_timeout(name, notify, || {
        entry.launch_uris_as_manager(
            &[],
            Some(context),
            glib::SpawnFlags::SEARCH_PATH | glib::SpawnFlags::DO_NOT_REAP_CHILD,
            None,
            Some(&mut on_pid),
        )
    })
    .map_err(|error| glib_text(&error))?;
    // Some launchers hand off to an existing instance and exit successfully. Only a non-zero exit or signal is a confirmed
    // failure.
    let deadline = Instant::now() + WATCH_TIMEOUT;
    while !children.is_empty() && Instant::now() < deadline {
        let mut index = 0;
        while index < children.len() {
            match exit_code(children[index]) {
                None => index += 1,
                Some(code) => {
                    children.remove(index);
                    if code != 0 {
                        let reason = if code > 0 {
                            format!("The application exited with code {code}.")
                        } else {
                            format!("The application stopped with signal {}.", -code)
                        };
                        return Err(format!(
                            "{reason} Diagnostic output is in the user journal (bingux-app-launch)."
                        ));
                    }
                }
            }
        }
        if !children.is_empty() {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(())
}

/// How a child ended (a signal is the negative number), or `None` while it
/// runs. A child that cannot be waited for (it was reaped elsewhere) counts as ended well.
fn exit_code(pid: i32) -> Option<i32> {
    let mut status = 0;
    // SAFETY: waitpid writes one int to a valid pointer.
    let done = unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) };
    match done {
        0 => None,
        -1 => Some(0),
        _ if libc::WIFEXITED(status) => Some(libc::WEXITSTATUS(status)),
        _ if libc::WIFSIGNALED(status) => Some(-libc::WTERMSIG(status)),
        _ => Some(0),
    }
}

/// A string quoted the way the launcher's messages quote an action name.
fn quoted(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// An ordinary application must not inherit a shell's negative nice. A deliberate positive nice and the scheduler policy are
/// kept; later external rules can still override.
fn reset_inherited_priority() {
    // SAFETY: errno is thread-local; getpriority has no pointer arguments.
    let (nice, failed) = unsafe {
        *libc::__errno_location() = 0;
        let nice = libc::getpriority(libc::PRIO_PROCESS as _, 0);
        (nice, nice == -1 && *libc::__errno_location() != 0)
    };
    if failed || nice >= 0 {
        return;
    }
    // SAFETY: setpriority has no pointer arguments.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, 0) } != 0 {
        eprintln!(
            "Could not reset inherited application priority: {}",
            std::io::Error::last_os_error()
        );
    }
}

/// The game id of `steam_app_<digits>`.
fn steam_game(identity: &str) -> Option<&str> {
    let digits = identity.strip_prefix("steam_app_")?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

fn launch_steam(game: &str, identity: &str, args: &Args) -> i32 {
    if args.action.is_some() {
        return report_failure(
            identity,
            "Steam shortcuts do not provide desktop actions.",
            args.notify_errors,
        );
    }
    if args.report_timeout {
        return report_failure(identity, NO_WINDOW, args.notify_errors);
    }
    let Some(handler) = gio::AppInfo::default_for_uri_scheme("steam") else {
        return report_failure(
            identity,
            "Steam's URI handler is not installed.",
            args.notify_errors,
        );
    };
    let context = LaunchContext::new(args.activation_token.as_deref());
    match handler.launch_uris(&[&format!("steam://rungameid/{game}")], Some(&context)) {
        Ok(()) => 0,
        Err(error) => report_failure(identity, error.message(), args.notify_errors),
    }
}

fn launch_local(args: &Args) -> Result<i32, Usage> {
    refresh_graphical_environment();
    reset_inherited_priority();
    let identity = args.desktop_id.as_str();
    // A launcher that is not installed (one on the desktop) is named by the absolute path of its file.
    let from_file = identity.starts_with('/') && identity.ends_with(".desktop");
    if identity.is_empty() || (identity.contains('/') && !from_file) {
        return Err(Usage(
            "Expected a desktop entry ID or the path of a desktop file".to_owned(),
        ));
    }
    if let Some(game) = steam_game(identity) {
        return Ok(launch_steam(game, identity, args));
    }
    if from_file {
        let Some(entry) = gio::DesktopAppInfo::from_filename(identity) else {
            let message = if Path::new(identity).is_file() {
                "The desktop entry exists, but it is invalid or its executable is unavailable."
            } else {
                "The desktop entry could not be found."
            };
            return Ok(report_failure(identity, message, args.notify_errors));
        };
        return Ok(start_entry(&entry, args));
    }
    // The ID may or may not carry the file extension, including when the application ID itself ends in .desktop (for example
    // org.telegram.desktop).
    let mut candidates = vec![format!("{identity}.desktop")];
    if identity.ends_with(".desktop") {
        candidates.insert(0, identity.to_owned());
    }
    let Some(entry) = candidates
        .iter()
        .find_map(|candidate| gio::DesktopAppInfo::new(candidate))
    else {
        let exists = std::iter::once(glib::user_data_dir())
            .chain(glib::system_data_dirs())
            .any(|directory| {
                candidates
                    .iter()
                    .any(|candidate| directory.join("applications").join(candidate).is_file())
            });
        let message = if exists {
            "The desktop entry exists, but it is invalid or its executable is unavailable."
        } else {
            "The installed desktop entry could not be found."
        };
        return Ok(report_failure(identity, message, args.notify_errors));
    };
    Ok(start_entry(&entry, args))
}

/// Starts `entry`, or says it will not start.
fn start_entry(entry: &gio::DesktopAppInfo, args: &Args) -> i32 {
    let display_name = entry.display_name().to_string();
    if args.report_timeout {
        return report_failure(&display_name, NO_WINDOW, true);
    }
    match launch_entry(entry, &display_name, args) {
        Ok(()) => 0,
        Err(message) => report_failure(&display_name, &message, args.notify_errors),
    }
}

fn launch_entry(entry: &gio::DesktopAppInfo, name: &str, args: &Args) -> Result<(), String> {
    let context = LaunchContext::new(args.activation_token.as_deref());
    let actions = entry.list_actions();
    let has = |wanted: &str| actions.iter().any(|action| action == wanted);
    if let Some(action) = &args.action
        && !has(action)
    {
        return Err(format!(
            "The desktop action {} is not available.",
            quoted(action)
        ));
    }
    let application = bus_application(entry);
    if let Some(application) = &application {
        start_bus_application(application)?;
    }
    if let Some(action) = &args.action {
        call_with_timeout(name, args.notify_errors, || {
            entry.launch_action(action, Some(&context));
        });
    } else if args.new_window && has("new-window") {
        call_with_timeout(name, args.notify_errors, || {
            entry.launch_action("new-window", Some(&context));
        });
    } else {
        launch_and_watch(entry, &context, name, args.notify_errors)?;
    }
    if application.is_some() {
        flush_session_bus()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn the_dock_command_line_is_read() {
        let args = parse(&strings(&[
            "--dock-feedback",
            "--new-window",
            "--",
            "org.example.App.desktop",
        ]))
        .expect("parses")
        .expect("not help");
        assert!(args.dock_feedback && args.new_window);
        assert_eq!(args.desktop_id, "org.example.App.desktop");
        let args = parse(&strings(&["--notify-errors", "--action=new-window", "a"]))
            .expect("parses")
            .expect("not help");
        assert!(args.notify_errors);
        assert_eq!(args.action.as_deref(), Some("new-window"));
        let args = parse(&strings(&["--activation-token", "T", "a", "--host-launch"]))
            .expect("parses")
            .expect("not help");
        assert_eq!(args.activation_token.as_deref(), Some("T"));
        assert!(args.host_launch, "an option may follow the ID");
    }

    #[test]
    fn a_bad_command_line_is_a_usage_error() {
        let message = |arguments: &[&str]| parse(&strings(arguments)).expect_err("usage").0;
        assert!(message(&[]).contains("desktop_id"));
        assert!(message(&["--new-window", "--action", "x", "a"]).contains("not allowed with"));
        assert!(message(&["--action"]).contains("expected one argument"));
        assert!(message(&["a", "b"]).contains("unrecognized arguments: b"));
        assert!(message(&["--nope", "a"]).contains("--nope"));
        assert_eq!(parse(&strings(&["--help"])), Ok(None));
    }

    #[test]
    fn the_display_variables_are_taken_from_the_user_managers_listing() {
        let listing = "DISPLAY=:7\nWAYLAND_DISPLAY=wayland-7\nXAUTHORITY=/run/user/1000/xauth\nIGNORED=value\nDISPLAY2=x\n";
        assert_eq!(
            graphical_environment(listing),
            [
                ("DISPLAY", ":7"),
                ("WAYLAND_DISPLAY", "wayland-7"),
                ("XAUTHORITY", "/run/user/1000/xauth")
            ]
        );
        assert!(graphical_environment("DISPLAY=\nPATH=/bin\nnothing").is_empty());
    }

    #[test]
    fn an_action_name_is_quoted_in_single_quotes() {
        assert_eq!(quoted("new-window"), "'new-window'");
        assert_eq!(quoted("it's"), "\"it's\"");
        assert_eq!(quoted("a\\b\n"), "'a\\\\b\\n'");
    }

    #[test]
    fn the_bus_error_loses_its_remote_prefix() {
        assert_eq!(
            without_remote_prefix(
                "GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name x was not provided by any .service files"
            ),
            "The name x was not provided by any .service files"
        );
        assert_eq!(without_remote_prefix("plain"), "plain");
    }

    #[test]
    fn a_steam_game_is_steam_app_and_digits() {
        assert_eq!(steam_game("steam_app_730"), Some("730"));
        assert_eq!(steam_game("steam_app_"), None);
        assert_eq!(steam_game("steam_app_7a"), None);
        assert_eq!(steam_game("steam_app_730.desktop"), None);
    }
}
