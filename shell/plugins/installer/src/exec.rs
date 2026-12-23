//! The programs the wizard runs, each on a [`Worker`] so that the plugin thread never waits for one: `nmcli` for the Network page,
//! `bingux-live-switch live` and `systemctl reboot`, and the write of a saved log. A program's name is the block's setting, so a
//! test names stand-ins.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bingux_shell_host::{LateWaker, Worker};

use crate::network::Scanned;
use crate::wizard::Program;

/// What a program finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Scanned(Scanned),
    Joined(bool),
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
    programs: Programs,
    waker: LateWaker,
    queue: Arc<Mutex<Vec<Done>>>,
    runs: Vec<Run>,
}

/// What `nmcli` printed, and whether it succeeded.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

impl Commands {
    pub fn new(programs: Programs, waker: LateWaker) -> Self {
        Self {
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

    fn spawn(&mut self, name: &str, body: impl FnOnce() -> Option<Done> + Send + 'static) {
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
            Err(error) => eprintln!("installer: a worker for {name} could not start: {error}"),
        }
    }

    /// Lists the wired devices and the Wi-Fi networks (`nmcli`, with a rescan when it likes).
    pub fn scan(&mut self) {
        let nmcli = self.programs.nmcli.clone();
        self.spawn("installer-scan", move || {
            let devices = run(
                &nmcli,
                &["--terse", "--fields", "DEVICE,TYPE,STATE", "device"],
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
            );
            Some(Done::Scanned(Scanned { devices, wifi }))
        });
    }

    /// Joins a network, waiting up to 30 s for it.
    pub fn join(&mut self, ssid: String, password: Option<String>) {
        let nmcli = self.programs.nmcli.clone();
        self.spawn("installer-join", move || {
            let mut args = vec!["--wait", "30", "device", "wifi", "connect", ssid.as_str()];
            if let Some(password) = &password {
                args.extend(["password", password.as_str()]);
            }
            Some(Done::Joined(run(&nmcli, &args).is_some()))
        });
    }

    /// Starts a program and does not wait for its answer.
    pub fn start(&mut self, program: Program) {
        let command = match program {
            Program::LiveSwitch => self.programs.live_switch.clone(),
            Program::Reboot => self.programs.reboot.clone(),
        };
        self.spawn("installer-start", move || {
            let (name, args) = command.split_first()?;
            match Command::new(name)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let _ = child.wait();
                }
                Err(error) => eprintln!("installer: {name} did not start: {error}"),
            }
            None
        });
    }

    /// Writes the log to `path`.
    pub fn save_log(&mut self, path: String, text: String) {
        self.spawn("installer-save", move || {
            let written =
                std::fs::File::create(&path).and_then(|mut file| file.write_all(text.as_bytes()));
            if let Err(error) = written {
                eprintln!("installer: the log could not be saved to {path}: {error}");
            }
            None
        });
    }
}
