//! The programs the wizard runs, each on a [`Worker`] so that the plugin thread never waits for one: `nmcli` for the Network page,
//! `bingux-live-switch live` and `systemctl reboot`, and the write of a saved log. A program's name is the block's setting, so a
//! test names stand-ins.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bingux_shell_host::{LateWaker, Say, Worker};
use gnoblin::LogLevel;

use crate::network::Scanned;
use crate::wizard::Program;

/// What a program finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Scanned(Scanned),
    /// A join ended: `ok` when it worked; `error` says why the program could not run at all (no thread for it).
    Joined {
        ok: bool,
        error: Option<String>,
    },
    /// The log was written to `path`, or `error` says why not.
    Saved {
        path: String,
        error: Option<String>,
    },
    /// A program ended: `error` says why it did not work (it did not start, or it exited with a failure).
    Started {
        program: Program,
        error: Option<String>,
    },
}

/// The programs by name: each a command and the arguments before the wizard's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Programs {
    pub nmcli: String,
    pub live_switch: Vec<String>,
    pub reboot: Vec<String>,
}

impl Default for Programs {
    fn default() -> Self {
        Self {
            nmcli: "nmcli".to_owned(),
            live_switch: vec!["bingux-live-switch".to_owned(), "live".to_owned()],
            reboot: vec!["systemctl".to_owned(), "reboot".to_owned()],
        }
    }
}

struct Run {
    done: Arc<AtomicBool>,
    _worker: Worker,
}

pub struct Commands {
    say: Box<dyn Say>,
    programs: Programs,
    waker: LateWaker,
    queue: Arc<Mutex<Vec<Done>>>,
    runs: Vec<Run>,
}

/// What `nmcli` printed, and whether it succeeded; `input` is written to its stdin (nothing a person typed goes on a command line).
fn run(program: &str, args: &[&str], input: Option<&str>) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // A program that exits before it reads its input closes the pipe: its exit status says what happened.
        let _ = stdin.write_all(input.as_bytes());
    }
    let output = child.wait_with_output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

impl Commands {
    /// `say` is where a worker that cannot start is logged (the plugin thread's [`Say`]).
    pub fn new(programs: Programs, waker: LateWaker, say: Box<dyn Say>) -> Self {
        Self {
            say,
            programs,
            waker,
            queue: Arc::new(Mutex::new(Vec::new())),
            runs: Vec::new(),
        }
    }

    /// What finished since the last call.
    pub fn take(&self) -> Vec<Done> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Runs `body` on a worker. A worker that cannot start answers with `failed`, as the program does when it cannot run, so
    /// the page that waits for the answer goes on.
    fn spawn(
        &mut self,
        name: &str,
        body: impl FnOnce() -> Option<Done> + Send + 'static,
        failed: impl FnOnce(&std::io::Error) -> Done,
    ) {
        self.runs.retain(|run| !run.done.load(Ordering::Acquire));
        let queue = Arc::clone(&self.queue);
        let waker = self.waker.clone();
        let done = Arc::new(AtomicBool::new(false));
        let finished = Arc::clone(&done);
        let worker = Worker::spawn(
            name,
            || {},
            move |_| {
                if let Some(answer) = body() {
                    queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(answer);
                    waker.wake();
                }
                finished.store(true, Ordering::Release);
            },
        );
        match worker {
            Ok(worker) => self.runs.push(Run {
                done,
                _worker: worker,
            }),
            Err(error) => {
                self.say.say(
                    LogLevel::Warn,
                    &format!("installer: no thread for {name}: {error}"),
                );
                self.queue
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(failed(&error));
                self.waker.wake();
            }
        }
    }

    /// Lists the wired devices and the Wi-Fi networks (`nmcli`, with a rescan when it likes).
    pub fn scan(&mut self) {
        let nmcli = self.programs.nmcli.clone();
        self.spawn(
            "installer-scan",
            move || {
                let devices = run(
                    &nmcli,
                    &["--terse", "--fields", "DEVICE,TYPE,STATE", "device"],
                    None,
                );
                let wifi = run(
                    &nmcli,
                    &[
                        "--terse",
                        "--escape",
                        "no",
                        "--fields",
                        "IN-USE,SIGNAL,SECURITY,SSID",
                        "device",
                        "wifi",
                        "list",
                        "--rescan",
                        "auto",
                    ],
                    None,
                );
                Some(Done::Scanned(Scanned {
                    devices,
                    wifi,
                    error: None,
                }))
            },
            |error| {
                Done::Scanned(Scanned {
                    devices: None,
                    wifi: None,
                    error: Some(error.to_string()),
                })
            },
        );
    }

    /// Joins a network, waiting up to 30 s for it.
    pub fn join(&mut self, ssid: String, password: Option<String>) {
        let nmcli = self.programs.nmcli.clone();
        self.spawn(
            "installer-join",
            move || {
                let (args, input) = join_command(&ssid, password.as_deref());
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                Some(Done::Joined {
                    ok: run(&nmcli, &args, input.as_deref()).is_some(),
                    error: None,
                })
            },
            |error| Done::Joined {
                ok: false,
                error: Some(error.to_string()),
            },
        );
    }

    /// Starts a program on a worker and reports how it ended.
    pub fn start(&mut self, program: Program) {
        let command = match program {
            Program::LiveSwitch => self.programs.live_switch.clone(),
            Program::Reboot => self.programs.reboot.clone(),
        };
        let named = command.first().cloned().unwrap_or_default();
        self.spawn(
            "installer-start",
            move || {
                let (name, args) = command.split_first()?;
                let error = match Command::new(name)
                    .args(args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                {
                    Ok(status) if status.success() => None,
                    Ok(status) => Some(format!("{name} {status}")),
                    Err(error) => Some(format!("{name} did not start: {error}")),
                };
                Some(Done::Started { program, error })
            },
            move |error| Done::Started {
                program,
                error: Some(format!("{named} did not start: {error}")),
            },
        );
    }

    /// Writes the log to a file in `/tmp` named for the time, and reports where it went or why it did not.
    pub fn save_log(&mut self, text: String) {
        self.spawn(
            "installer-save",
            move || {
                let path = format!(
                    "/tmp/bingux-installer-{}.log",
                    jiff::Zoned::now().strftime("%Y%m%d-%H%M%S")
                );
                let error = write_log(&path, &text);
                Some(Done::Saved { path, error })
            },
            |error| Done::Saved {
                path: "/tmp".to_owned(),
                error: Some(format!("no thread for the write: {error}")),
            },
        );
    }
}

/// The arguments of `nmcli` for joining `ssid`, and what goes to its stdin. `--ask` makes nmcli read the password from its stdin: on
/// the command line any process could read it.
fn join_command(ssid: &str, password: Option<&str>) -> (Vec<String>, Option<String>) {
    let mut args = vec!["--wait".to_owned(), "30".to_owned()];
    if password.is_some() {
        args.push("--ask".to_owned());
    }
    args.extend(
        ["device", "wifi", "connect", ssid]
            .into_iter()
            .map(str::to_owned),
    );
    (args, password.map(|password| format!("{password}\n")))
}

/// Writes `text` to `path`; the error's words when that did not work.
fn write_log(path: &str, text: &str) -> Option<String> {
    std::fs::File::create(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .err()
        .map(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;
    impl Say for Quiet {
        fn say(&self, _: LogLevel, _: &str) {}
    }

    #[test]
    fn a_log_that_cannot_be_written_says_why_and_one_that_can_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.log");
        assert_eq!(write_log(good.to_str().unwrap(), "line one\n"), None);
        assert_eq!(std::fs::read_to_string(&good).unwrap(), "line one\n");
        let bad = dir.path().join("no-such-directory").join("bad.log");
        let why = write_log(bad.to_str().unwrap(), "line one\n").expect("the write fails");
        assert!(why.contains("No such file"), "{why}");
    }

    #[test]
    fn a_secured_join_asks_nmcli_for_the_password_on_stdin_and_never_puts_it_in_the_arguments() {
        let (args, input) = join_command("HomeNet", Some("hunter2 hunter2"));
        assert_eq!(
            args,
            [
                "--wait", "30", "--ask", "device", "wifi", "connect", "HomeNet"
            ]
        );
        assert_eq!(input.as_deref(), Some("hunter2 hunter2\n"));
        assert!(args.iter().all(|arg| !arg.contains("hunter2")));
    }

    #[test]
    fn an_open_join_has_no_ask_and_no_input() {
        let (args, input) = join_command("OpenAir", None);
        assert_eq!(
            args,
            ["--wait", "30", "device", "wifi", "connect", "OpenAir"]
        );
        assert_eq!(input, None);
    }

    #[test]
    fn input_goes_to_the_program_s_stdin_and_not_to_its_arguments() {
        let out = run(
            "sh",
            &["-c", "read word; echo \"got $word\""],
            Some("secret\n"),
        );
        assert_eq!(out.as_deref(), Some("got secret\n"));
        assert_eq!(run("sh", &["-c", "exit 3"], None), None);
    }

    fn wait_for(commands: &Commands) -> Done {
        for _ in 0..400 {
            if let Some(done) = commands.take().pop() {
                return done;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("nothing finished");
    }

    #[test]
    fn a_program_that_fails_or_is_missing_reports_why() {
        let programs = Programs {
            nmcli: "nmcli".to_owned(),
            live_switch: vec!["sh".to_owned(), "-c".to_owned(), "exit 1".to_owned()],
            reboot: vec!["/nonexistent/reboot".to_owned()],
        };
        let mut commands = Commands::new(programs, LateWaker::new(), Box::new(Quiet));
        commands.start(Program::LiveSwitch);
        assert!(matches!(
            wait_for(&commands),
            Done::Started { program: Program::LiveSwitch, error: Some(error) } if error.contains("exit status: 1")
        ));
        commands.start(Program::Reboot);
        assert!(matches!(
            wait_for(&commands),
            Done::Started { program: Program::Reboot, error: Some(error) } if error.contains("did not start")
        ));
    }

    #[test]
    fn a_program_that_works_reports_no_error() {
        let programs = Programs {
            nmcli: "nmcli".to_owned(),
            live_switch: vec!["true".to_owned()],
            reboot: vec!["true".to_owned()],
        };
        let mut commands = Commands::new(programs, LateWaker::new(), Box::new(Quiet));
        commands.start(Program::Reboot);
        assert_eq!(
            wait_for(&commands),
            Done::Started {
                program: Program::Reboot,
                error: None
            }
        );
    }

    #[test]
    fn a_log_that_cannot_be_written_says_so_and_one_that_can_names_its_file() {
        let mut commands = Commands::new(Programs::default(), LateWaker::new(), Box::new(Quiet));
        commands.save_log("one\n".to_owned());
        let Done::Saved { path, error } = wait_for(&commands) else {
            panic!("a save");
        };
        assert!(
            path.starts_with("/tmp/bingux-installer-") && path.ends_with(".log"),
            "{path}"
        );
        assert_eq!(error, None);
        assert_eq!(
            std::fs::read_to_string(&path).ok().as_deref(),
            Some("one\n")
        );
        let _ = std::fs::remove_file(path);
    }
}
