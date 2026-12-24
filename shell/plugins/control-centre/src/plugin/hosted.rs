//! The session manager's part of the plugin (`BsmSession.qml`, `SessionPower.qml`, `ControlCentre.qml:214-225`).
//!
//! In a session the session manager hosts (`BSM_SESSION_ID` is set) the card sends every session action to `bsmctl` and shows what
//! the manager reports. The programs run on workers (`bsmctl` waits for the manager, and the plugin thread is the compositor's):
//! one worker runs a request and answers, another keeps `bsmctl monitor --json` open for as long as the plugin lives and posts
//! each event it prints. The tracking itself is [`crate::bsm::Client`].

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bingux_shell_host::Say;
use bingux_shell_host::Stop;
use gnoblin::{Host, LogLevel};

use super::Plugin;
use crate::bsm::{self, Answer, Client, Event, Finished, Request, Status};
use crate::model::{Manager, SessionAction};
use crate::work::Tx;

/// How long the monitor waits before it is started again after it ended, the first time and at most (`monitorBackoff`).
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const LAST_BACKOFF: Duration = Duration::from_secs(30);

/// What the plugin keeps of the session manager.
pub struct Hosting {
    /// The session is hosted by the session manager.
    pub hosted: bool,
    /// The program that makes a request and that follows the monitor.
    program: String,
    client: Client,
    /// The action the power page asked for, until its outcome is shown (`inFlight`).
    in_flight: Option<SessionAction>,
    /// The monitor's worker.
    monitor: Option<Arc<Stop>>,
}

impl Hosting {
    /// Reads `BSM_SESSION_ID` and `BINGUX_BSMCTL`.
    pub fn from_env() -> Self {
        Self {
            hosted: bsm::integrated_by_env(),
            program: bsm::program(),
            client: Client::new(),
            in_flight: None,
            monitor: None,
        }
    }
}

impl Plugin {
    /// Puts who carries out the page's actions, and the phase of the open request, into the view. A hosted page is busy exactly
    /// while a request is open.
    pub(super) fn show_manager(&self) {
        let (manager, busy) = {
            let hosting = self.hosting.borrow();
            if hosting.hosted {
                (
                    Manager::Hosted {
                        phase: hosting.client.phase_label(),
                    },
                    Some(hosting.client.busy()),
                )
            } else {
                (Manager::Standalone, None)
            }
        };
        self.hub.view(|view| {
            view.session.manager = manager;
            if let Some(busy) = busy {
                view.session.busy = busy;
            }
        });
    }

    /// Puts a session manager in place of the environment's: `program` is what runs in place of `bsmctl`. For tests.
    pub fn use_bsm(&self, hosted: bool, program: &str) {
        {
            let mut hosting = self.hosting.borrow_mut();
            hosting.hosted = hosted;
            program.clone_into(&mut hosting.program);
        }
        self.show_manager();
    }

    /// The power page's action: asked of the session manager, whose outcome the page then shows (`SessionPower.execute`).
    pub(super) fn session_ask(&self, action: SessionAction) {
        if self.hosting.borrow().client.busy() {
            return;
        }
        self.hub.view(|view| view.session.error.clear());
        self.hosting.borrow_mut().in_flight = Some(action);
        if !self.request_hosted(action.request(), false) {
            self.hosting.borrow_mut().in_flight = None;
            self.hub.view(|view| {
                view.session.error =
                    "Power options are not available. Try again in a moment.".to_owned();
            });
        }
    }

    /// Asks the session manager for `request` on a worker; false when the session is not hosted or a request is open
    /// (`BsmSession.request`). `notify` asks for a notice if it fails.
    pub(super) fn request_hosted(&self, request: Request, notify: bool) -> bool {
        let program = {
            let mut hosting = self.hosting.borrow_mut();
            if !hosting.hosted || !hosting.client.begin(request, notify) {
                return false;
            }
            hosting.program.clone()
        };
        self.show_manager();
        let started = self.tx.start("bingux-cc-bsm-request", move |_, tx| {
            let answer = ask(&program, request);
            tx.post(move |plugin| plugin.bsm_answered(answer));
        });
        if started.is_none() {
            self.bsm_answered(Answer::Refused {
                code: "unavailable".to_owned(),
                detail: String::new(),
            });
        }
        true
    }

    /// `bsmctl ACTION` answered.
    pub fn bsm_answered(&self, answer: Answer) {
        let finished = self.hosting.borrow_mut().client.answered(answer);
        self.followed(finished);
    }

    /// The monitor printed an event.
    pub fn bsm_event(&self, event: &Event) {
        let finished = self.hosting.borrow_mut().client.observe(event);
        self.followed(finished);
    }

    /// The monitor ended: an open request fails, since the monitor is the only evidence of an outcome.
    pub fn bsm_monitor_lost(&self) {
        let finished = self.hosting.borrow_mut().client.monitor_lost();
        self.followed(finished);
    }

    /// What follows a change of the tracked operation: the page shows it, a failure its request asked to hear about is said in a
    /// notice, and the outcome of the action the page asked for becomes the page's error or its end (`Connections`,
    /// `SessionPower.qml:184-194`).
    fn followed(&self, finished: Option<Finished>) {
        self.show_manager();
        let Some(finished) = finished else { return };
        if let Some((title, text)) = finished.notice {
            self.notify_failure(title, text);
        }
        let ours = {
            let mut hosting = self.hosting.borrow_mut();
            let ours =
                hosting.in_flight.map(SessionAction::request) == Some(finished.operation.request);
            if ours {
                hosting.in_flight = None;
                hosting.client.dismiss();
            }
            ours
        };
        if ours {
            let error = if finished.operation.status == Status::Completed {
                String::new()
            } else {
                finished.operation.failure_text()
            };
            self.hub.view(|view| {
                view.session.error = error;
                view.session.pending = None;
            });
            self.show_manager();
        }
    }

    /// Says in a notification that a request failed (`ShellNotifications.send`).
    fn notify_failure(&self, title: String, text: String) {
        let notification = bingux_ui::platform::notify::Notification::new(title)
            .body(text)
            .app_name("Bingux")
            .icon("dialog-error-symbolic");
        let poster = self.host.as_ref().map(Host::poster);
        let spawned = std::thread::Builder::new()
            .name("bingux-cc-notify".to_owned())
            .spawn(move || {
                if let Err(error) = bingux_ui::platform::notify::send(&notification)
                    && let Some(poster) = poster
                {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!("control-centre: the notice was not delivered: {error}"),
                    );
                }
            });
        if let (Err(error), Some(host)) = (spawned, &self.host) {
            host.say(
                LogLevel::Warn,
                &format!("control-centre: a notice could not be sent: {error}"),
            );
        }
    }

    /// Starts following the session manager: one `bsmctl monitor --json` that stays up for as long as the plugin does, and is
    /// started again, after a growing wait, when it ends (`monitorProcess`). Nothing starts when the session is not hosted.
    pub fn start_monitor(&self) {
        let program = {
            let hosting = self.hosting.borrow();
            if !hosting.hosted || hosting.monitor.is_some() {
                return;
            }
            hosting.program.clone()
        };
        let child: Arc<Mutex<Option<Child>>> = Arc::default();
        let waking = Arc::clone(&child);
        let stop = self.tx.start_waking(
            "bingux-cc-bsm-monitor",
            move || kill(&waking),
            move |stop, tx| follow(&program, &child, stop, tx),
        );
        self.hosting.borrow_mut().monitor = stop;
    }
}

/// Runs `program ACTION --json` and reads its answer.
fn ask(program: &str, request: Request) -> Answer {
    let output = Command::new(program)
        .arg(request.verb())
        .arg("--json")
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) => bsm::parse_request(
            output.status.success(),
            &String::from_utf8_lossy(&output.stdout),
            &String::from_utf8_lossy(&output.stderr),
        ),
        // A program that cannot be started never answers.
        Err(_) => Answer::Refused {
            code: "unavailable".to_owned(),
            detail: String::new(),
        },
    }
}

/// Ends the monitor's program, so that the worker's read ends.
fn kill(slot: &Mutex<Option<Child>>) {
    if let Some(child) = slot.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        let _ = child.kill();
    }
}

/// The monitor worker: runs `program monitor --json`, posts every event it prints, and runs it again after it ended.
fn follow(program: &str, slot: &Mutex<Option<Child>>, stop: &Stop, tx: &Tx) {
    let mut backoff = FIRST_BACKOFF;
    while !stop.is_set() {
        let spawned = Command::new(program)
            .args(["monitor", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut running) = spawned {
            let stdout = running.stdout.take();
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(running);
            // The plugin may have retired between the start and the store: nothing would have killed the program.
            if stop.is_set() {
                kill(slot);
            }
            if let Some(stdout) = stdout {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(event) = bsm::parse_event(&line) {
                        backoff = FIRST_BACKOFF;
                        tx.post(move |plugin| plugin.bsm_event(&event));
                    }
                }
            }
            if let Some(mut ended) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                let _ = ended.kill();
                let _ = ended.wait();
            }
        }
        if stop.is_set() {
            break;
        }
        tx.post(|plugin| plugin.bsm_monitor_lost());
        if stop.sleep(backoff) {
            break;
        }
        backoff = (backoff * 2).min(LAST_BACKOFF);
    }
}
