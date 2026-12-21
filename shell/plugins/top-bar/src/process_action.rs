//! What the Processes page does to the selected processes (`HardwareDetails.qml`: `processAction`): `bingux-helper process-action
//! --batch ACTION` gets the processes as JSON on its input, checks each by pid and start time, and says what happened.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use bingux_shell_host::LateWaker;

use crate::wire::{self, Outbox};

/// One thing to do to the selected processes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Copy,
    Pause,
    Resume,
    End,
    Kill,
}

impl Action {
    fn word(self) -> &'static str {
        match self {
            Action::Copy => "copy",
            Action::Pause => "pause",
            Action::Resume => "resume",
            Action::End => "end",
            Action::Kill => "kill",
        }
    }
}

/// A process as the helper identifies it: a pid is only the process it was when it started at `start_time`.
pub type Target = (u32, u64);

/// The JSON the helper reads (`[{"pid":1,"startTime":2}]`).
pub fn batch(targets: &[Target]) -> String {
    let items: Vec<String> = targets
        .iter()
        .map(|(pid, start)| format!("{{\"pid\":{pid},\"startTime\":{start}}}"))
        .collect();
    format!("[{}]\n", items.join(","))
}

/// The plugin's side: asks, and reads what the helper said.
pub struct Handle {
    requests: Sender<(Action, Vec<Target>)>,
    replies: Receiver<String>,
}

impl Handle {
    pub fn send(&self, action: Action, targets: Vec<Target>) {
        let _ = self.requests.send((action, targets));
    }

    pub fn drain(&self) -> Vec<String> {
        self.replies.try_iter().collect()
    }
}

/// Starts the worker; one action runs at a time.
pub fn start(wake: &LateWaker) -> Handle {
    let (requests, queue) = mpsc::channel::<(Action, Vec<Target>)>();
    let (outbox, replies): (Outbox<String>, _) = wire::channel(wake);
    let _ = std::thread::Builder::new()
        .name("top-bar-process-action".to_owned())
        .spawn(move || {
            for (action, targets) in queue {
                let said = run(action, &targets);
                if outbox.send(said).is_err() {
                    return;
                }
            }
        });
    Handle { requests, replies }
}

fn run(action: Action, targets: &[Target]) -> String {
    let binary = std::env::var("BINGUX_HELPER_BIN")
        .ok()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "bingux-helper".to_owned());
    let child = Command::new(binary)
        .args(["process-action", "--batch", action.word()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return "The process helper could not be started.".to_owned();
    };
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(batch(targets).as_bytes());
    }
    match child.wait_with_output() {
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if error.is_empty() { said } else { error }
        }
        Err(_) => "The process helper stopped.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_reads_each_process_with_its_start_time() {
        assert_eq!(
            batch(&[(1, 2), (30, 0)]),
            "[{\"pid\":1,\"startTime\":2},{\"pid\":30,\"startTime\":0}]\n"
        );
        assert_eq!(batch(&[]), "[]\n");
    }
}
